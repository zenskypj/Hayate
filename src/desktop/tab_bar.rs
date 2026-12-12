use std::{ffi::c_void, ptr};

use crate::browser::settings::{
    HORIZONTAL_TAB_WIDTHS, Settings, TabBarPosition, VERTICAL_TAB_WIDTHS,
};

use super::{State, callback, connect, gtk::*, icon::Icon, style_class};

pub(super) struct Widgets {
    bar: *mut Widget,
    title_slot: *mut Widget,
    content: *mut Widget,
    scroll: *mut Widget,
    pub(super) resize_edge: *mut Widget,
    pub(super) strip: *mut Widget,
    pub(super) add_button: *mut Widget,
    pub(super) search_button: *mut Widget,
    position: TabBarPosition,
    column_width: i32,
    resize: Option<Resize>,
}

impl Widgets {
    pub(super) unsafe fn new(titlebar: *mut Widget, content: *mut Widget) -> Self {
        unsafe {
            let title_slot = gtk_box_new(BOX_HORIZONTAL, 0);
            let drag_space = gtk_label_new(c"".as_ptr());
            gtk_widget_set_size_request(drag_space, 42, -1);
            gtk_widget_set_hexpand(title_slot, 1);
            gtk_header_bar_set_custom_title(titlebar, title_slot);

            let bar = gtk_box_new(BOX_HORIZONTAL, 0);
            let scroll = gtk_scrolled_window_new(ptr::null_mut(), ptr::null_mut());
            let resize_edge = resize_handle();
            gtk_box_pack_start(content, resize_edge, 0, 0, 0);
            let strip = gtk_box_new(BOX_HORIZONTAL, 0);
            let add_button = Icon::Add.button(c"新しいタブ (Ctrl+T)");
            let search_button = Icon::Search.button(c"タブを検索 (Ctrl+Shift+A)");
            gtk_widget_set_name(bar, c"hayate-tabs".as_ptr());
            gtk_widget_set_name(scroll, c"hayate-tab-strip".as_ptr());
            gtk_widget_set_name(add_button, c"hayate-new-tab".as_ptr());
            style_class(search_button, c"hayate-tool-button");
            gtk_scrolled_window_set_policy(scroll, POLICY_AUTOMATIC, POLICY_NEVER);
            gtk_container_add(scroll, strip);
            gtk_box_pack_start(bar, scroll, 1, 1, 0);
            gtk_box_pack_start(bar, add_button, 0, 0, 0);
            gtk_box_pack_start(bar, search_button, 0, 0, 0);
            gtk_box_pack_start(title_slot, bar, 1, 1, 0);
            gtk_box_pack_start(title_slot, drag_space, 0, 0, 0);
            Self {
                bar,
                title_slot,
                content,
                scroll,
                resize_edge,
                strip,
                add_button,
                search_button,
                position: TabBarPosition::Top,
                column_width: 240,
                resize: None,
            }
        }
    }

    pub(super) fn position(&self) -> TabBarPosition {
        self.position
    }

    pub(super) fn set_column_width(&mut self, width: u16) {
        self.column_width = i32::from(width);
        self.apply_width();
    }

    fn apply_width(&self) {
        let width = if self.position == TabBarPosition::Top {
            -1
        } else {
            self.column_width
        };
        unsafe { gtk_widget_set_size_request(self.bar, width, -1) };
    }

    pub(super) fn set_position(&mut self, position: TabBarPosition) {
        if position == self.position {
            return;
        }
        let vertical = position != TabBarPosition::Top;
        unsafe {
            if vertical != (self.position != TabBarPosition::Top) {
                let (orientation, horizontal_policy, vertical_policy) = if vertical {
                    (BOX_VERTICAL, POLICY_NEVER, POLICY_AUTOMATIC)
                } else {
                    (BOX_HORIZONTAL, POLICY_AUTOMATIC, POLICY_NEVER)
                };
                gtk_orientable_set_orientation(self.bar, orientation);
                gtk_orientable_set_orientation(self.strip, orientation);
                gtk_scrolled_window_set_policy(self.scroll, horizontal_policy, vertical_policy);
                let style = gtk_widget_get_style_context(self.bar);
                if vertical {
                    gtk_style_context_add_class(style, c"vertical-tabs".as_ptr());
                    move_to(self.bar, self.content, 0, 0);
                } else {
                    gtk_style_context_remove_class(style, c"vertical-tabs".as_ptr());
                    move_to(self.bar, self.title_slot, 1, 0);
                }
            }
            if vertical {
                let index = if position == TabBarPosition::Left {
                    0
                } else {
                    -1
                };
                if position == TabBarPosition::Left {
                    gtk_box_reorder_child(self.content, self.bar, index);
                    gtk_box_reorder_child(self.content, self.resize_edge, 1);
                } else {
                    gtk_box_reorder_child(self.content, self.resize_edge, -1);
                    gtk_box_reorder_child(self.content, self.bar, index);
                }
            }
        }
        self.resize = None;
        unsafe { gtk_widget_set_visible(self.resize_edge, vertical.into()) };
        self.position = position;
        self.apply_width();
    }
}

unsafe fn move_to(widget: *mut Widget, parent: *mut Widget, expand: i32, index: i32) {
    unsafe {
        // A box owns its children. Keep the widget alive while switching parents.
        let reference = g_object_ref(widget.cast());
        gtk_container_remove(gtk_widget_get_parent(widget), widget);
        gtk_box_pack_start(parent, widget, expand, 1, 0);
        gtk_box_reorder_child(parent, widget, index);
        g_object_unref(reference);
    }
}

struct Resize {
    handle: *mut Widget,
    root_x: f64,
    width: u16,
}

pub(super) unsafe fn resize_handle() -> *mut Widget {
    unsafe {
        let handle = gtk_event_box_new();
        style_class(handle, c"hayate-tab-resize");
        gtk_widget_set_no_show_all(handle, 1);
        gtk_widget_set_size_request(handle, 7, -1);
        gtk_widget_set_tooltip_text(handle, c"ドラッグしてタブの幅を変更".as_ptr());
        handle
    }
}

pub(super) unsafe fn connect_resize(handle: *mut Widget, data: *mut c_void) {
    unsafe {
        let drag = gtk_gesture_drag_new(handle);
        gtk_gesture_single_set_button(drag, 1);
        gtk_event_controller_set_propagation_phase(drag, 1); // GTK_PHASE_CAPTURE
        g_object_set_data_full(
            handle.cast(),
            c"hayate-resize-gesture".as_ptr(),
            drag.cast(),
            Some(g_object_unref),
        );
        connect(handle, c"realize", resize_cursor as *const c_void, data);
        for (signal, handler) in [
            (c"drag-begin", resize_begin as *const c_void),
            (c"drag-update", resize_motion as *const c_void),
            (c"drag-end", resize_end as *const c_void),
            (c"cancel", resize_cancel as *const c_void),
        ] {
            connect(drag, signal, handler, data);
        }
    }
}

extern "C" fn resize_cursor(handle: *mut Widget, _: *mut c_void) {
    unsafe {
        let cursor =
            gdk_cursor_new_from_name(gtk_widget_get_display(handle), c"col-resize".as_ptr());
        if !cursor.is_null() {
            gdk_window_set_cursor(gtk_widget_get_window(handle), cursor);
            g_object_unref(cursor.cast());
        }
    }
}

fn drag_root_x(gesture: *mut Widget) -> Option<f64> {
    unsafe {
        let event =
            gtk_gesture_get_last_event(gesture, gtk_gesture_single_get_current_sequence(gesture));
        if event.is_null() {
            return None;
        }
        let (mut x, mut y) = (0.0, 0.0);
        (gdk_event_get_root_coords(event, &mut x, &mut y) != 0).then_some(x)
    }
}

extern "C" fn resize_begin(gesture: *mut Widget, _: f64, _: f64, data: *mut c_void) {
    let Some(root_x) = drag_root_x(gesture) else {
        return;
    };
    let handle = unsafe { gtk_event_controller_get_widget(gesture) };
    callback(data, |state| {
        let width = match state.tab_bar.position() {
            TabBarPosition::Top => state.horizontal_tab_width,
            _ => state.vertical_tab_width,
        };
        state.tab_bar.resize = Some(Resize {
            handle,
            root_x,
            width,
        });
        1
    });
    // Claim the sequence before the title bar starts a window move.
    unsafe { gtk_gesture_set_state(gesture, 1) }; // GTK_EVENT_SEQUENCE_CLAIMED
}

fn apply_resize(state: &mut State, width: u16) {
    match state.tab_bar.position() {
        TabBarPosition::Top => state.horizontal_tab_width = width,
        _ => {
            state.vertical_tab_width = width;
            state.tab_bar.set_column_width(width);
        }
    }
    state.fit_tab_titles();
}

fn resize_to_pointer(state: &mut State, handle: *mut Widget, root_x: f64) -> Option<(u16, u16)> {
    let start = state
        .tab_bar
        .resize
        .as_ref()
        .filter(|resize| resize.handle == handle)?;
    let position = state.tab_bar.position();
    let limits = if position == TabBarPosition::Top {
        HORIZONTAL_TAB_WIDTHS
    } else {
        VERTICAL_TAB_WIDTHS
    };
    let direction = if position == TabBarPosition::Right {
        -1.0
    } else {
        1.0
    };
    let original = start.width;
    let width = (f64::from(original) + (root_x - start.root_x) * direction)
        .round()
        .clamp(f64::from(*limits.start()), f64::from(*limits.end())) as u16;
    apply_resize(state, width);
    Some((original, width))
}

extern "C" fn resize_motion(gesture: *mut Widget, _: f64, _: f64, data: *mut c_void) {
    let Some(x) = drag_root_x(gesture) else {
        return;
    };
    let handle = unsafe { gtk_event_controller_get_widget(gesture) };
    callback(data, |state| {
        resize_to_pointer(state, handle, x).is_some().into()
    });
}

extern "C" fn resize_end(gesture: *mut Widget, _: f64, _: f64, data: *mut c_void) {
    let handle = unsafe { gtk_event_controller_get_widget(gesture) };
    callback(data, |state| {
        let Some((original, width)) =
            drag_root_x(gesture).and_then(|x| resize_to_pointer(state, handle, x))
        else {
            cancel_resize(state, handle);
            return 0;
        };
        state.tab_bar.resize = None;
        if original != width {
            let mut settings = Settings::load();
            match state.tab_bar.position() {
                TabBarPosition::Top => settings.horizontal_tab_width = width,
                _ => settings.vertical_tab_width = width,
            }
            settings.save();
        }
        1
    });
}

extern "C" fn resize_cancel(gesture: *mut Widget, _: *mut c_void, data: *mut c_void) {
    let handle = unsafe { gtk_event_controller_get_widget(gesture) };
    callback(data, |state| {
        cancel_resize(state, handle);
        0
    });
}

fn cancel_resize(state: &mut State, handle: *mut Widget) {
    if state
        .tab_bar
        .resize
        .as_ref()
        .is_some_and(|resize| resize.handle == handle)
    {
        let width = state.tab_bar.resize.take().unwrap().width;
        apply_resize(state, width);
    }
}
