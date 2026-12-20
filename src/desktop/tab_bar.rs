use std::{
    ffi::{c_int, c_void},
    ptr,
};

use crate::browser::settings::{
    HORIZONTAL_TAB_WIDTHS, Settings, TabBarPosition, VERTICAL_TAB_WIDTHS,
};

use super::{State, callback, connect, gtk::*, icon::Icon, style_class};

struct Strip {
    bar: *mut Widget,
    scroll: *mut Widget,
    resize_edge: *mut Widget,
    strip: *mut Widget,
    add_button: *mut Widget,
    search_button: *mut Widget,
    workspace_button: *mut Widget,
    split_button: *mut Widget,
}

pub(super) struct Widgets {
    mounted: Option<Strip>,
    pub(super) title_slot: *mut Widget,
    content: *mut Widget,
    position: TabBarPosition,
    column_width: i32,
    column_limit: i32,
    resize: Option<Resize>,
}

impl Widgets {
    pub(super) fn relabel(&self) {
        let Some(strip) = &self.mounted else {
            return;
        };
        unsafe {
            crate::desktop::icon::relabel(strip.add_button, crate::desktop::icon::tip_add());
            crate::desktop::icon::relabel(strip.search_button, crate::desktop::icon::tip_search());
            crate::desktop::icon::relabel(
                strip.workspace_button,
                crate::desktop::icon::tip_workspaces(),
            );
            crate::desktop::icon::relabel(strip.split_button, crate::desktop::icon::tip_split());
        }
    }

    pub(super) unsafe fn new(titlebar: *mut Widget, content: *mut Widget) -> Self {
        unsafe {
            let title_slot = gtk_box_new(BOX_HORIZONTAL, 0);
            let drag_space = gtk_label_new(c"".as_ptr());
            gtk_widget_set_size_request(drag_space, super::dpi::px(42), -1);
            gtk_widget_set_hexpand(title_slot, 1);
            gtk_header_bar_set_custom_title(titlebar, title_slot);

            gtk_box_pack_start(title_slot, drag_space, 0, 0, 0);
            Self {
                mounted: None,
                title_slot,
                content,
                position: TabBarPosition::Top,
                column_width: 240,
                column_limit: i32::from(*VERTICAL_TAB_WIDTHS.end()),
                resize: None,
            }
        }
    }

    pub(super) fn strip(&self) -> *mut Widget {
        self.mounted.as_ref().expect("tab bar mounted").strip
    }

    pub(super) fn search_button(&self) -> *mut Widget {
        self.mounted
            .as_ref()
            .expect("tab bar mounted")
            .search_button
    }

    pub(super) fn workspace_button(&self) -> *mut Widget {
        self.mounted
            .as_ref()
            .expect("tab bar mounted")
            .workspace_button
    }
    pub(super) fn split_button(&self) -> *mut Widget {
        self.mounted.as_ref().expect("tab bar mounted").split_button
    }

    unsafe fn mount(&mut self, tools: *mut Widget, data: *mut c_void) {
        let content = self.content;
        unsafe {
            let bar = gtk_box_new(BOX_HORIZONTAL, 0);
            let scroll = gtk_scrolled_window_new(ptr::null_mut(), ptr::null_mut());
            let resize_edge = resize_handle();
            gtk_box_pack_start(content, resize_edge, 0, 0, 0);
            let strip = gtk_box_new(BOX_HORIZONTAL, 0);
            let add_button = Icon::Add.button(crate::desktop::icon::tip_add());
            let search_button = Icon::Search.button(crate::desktop::icon::tip_search());
            gtk_widget_set_name(bar, c"hayate-tabs".as_ptr());
            gtk_widget_set_name(scroll, c"hayate-tab-strip".as_ptr());
            gtk_widget_set_name(add_button, c"hayate-new-tab".as_ptr());
            style_class(search_button, c"hayate-tool-button");
            gtk_scrolled_window_set_policy(scroll, POLICY_AUTOMATIC, POLICY_NEVER);
            gtk_container_add(scroll, strip);
            gtk_box_pack_start(bar, scroll, 1, 1, 0);
            gtk_box_pack_start(strip, add_button, 0, 0, 0);
            gtk_box_pack_start(bar, search_button, 0, 0, 0);
            gtk_box_pack_start(self.title_slot, bar, 1, 1, 0);
            gtk_box_reorder_child(self.title_slot, bar, 0);
            super::drag_ui::connect_tabs(strip, data);
            connect_resize(resize_edge, data);
            connect(
                add_button,
                c"clicked",
                super::new_tab as *const c_void,
                data,
            );
            connect(
                add_button,
                c"clicked",
                super::dismiss as *const c_void,
                data,
            );
            connect(
                search_button,
                c"clicked",
                super::search_tabs as *const c_void,
                data,
            );
            let workspace_button = Icon::Workspaces.button(crate::desktop::icon::tip_workspaces());
            let split_button = Icon::Split.button(crate::desktop::icon::tip_split());
            for button in [workspace_button, split_button] {
                style_class(button, c"hayate-tool-button");
                gtk_box_pack_start(tools, button, 0, 0, 0);
            }
            gtk_box_reorder_child(tools, workspace_button, 3);
            gtk_box_reorder_child(tools, split_button, 4);
            connect(
                split_button,
                c"clicked",
                super::toggle_split as *const c_void,
                data,
            );
            connect(
                workspace_button,
                c"clicked",
                super::open_workspaces as *const c_void,
                data,
            );
            self.mounted = Some(Strip {
                workspace_button,
                split_button,
                bar,
                scroll,
                resize_edge,
                strip,
                add_button,
                search_button,
            });
            let position = std::mem::replace(&mut self.position, TabBarPosition::Top);
            self.set_position(position);
            gtk_widget_show_all(bar);
        }
    }

    pub(super) fn cancel_sidebar_resize(&mut self, handle: *mut Widget) {
        if self
            .resize
            .as_ref()
            .is_some_and(|resize| resize.handle == handle)
        {
            self.resize = None;
        }
    }

    pub(super) fn configure(
        &mut self,
        visible: bool,
        modules: crate::browser::settings::Modules,
        tools: *mut Widget,
        data: *mut c_void,
    ) {
        unsafe {
            if !visible {
                if let Some(ui) = self.mounted.take() {
                    self.resize = None;
                    gtk_widget_destroy(ui.workspace_button);
                    gtk_widget_destroy(ui.split_button);
                    gtk_widget_destroy(ui.bar);
                    gtk_widget_destroy(ui.resize_edge);
                }
                return;
            }
            if self.mounted.is_none() {
                self.mount(tools, data);
            }
            if let Some(ui) = &self.mounted {
                gtk_widget_set_visible(
                    ui.workspace_button,
                    (modules.tabs && modules.workspaces).into(),
                );
                gtk_widget_set_visible(ui.split_button, (modules.tabs && modules.split).into());
                gtk_widget_set_visible(ui.add_button, modules.tabs.into());
                gtk_widget_set_visible(
                    ui.search_button,
                    (modules.tabs && modules.tab_search).into(),
                );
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

    pub(super) fn is_resizing(&self) -> bool {
        self.resize.is_some()
    }

    pub(super) fn reserve_page_width(&mut self, available: i32) {
        if self.mounted.is_none() || available <= 1 {
            return;
        }
        let limit = (super::dpi::logical(available) - 252).clamp(
            i32::from(*VERTICAL_TAB_WIDTHS.start()),
            i32::from(*VERTICAL_TAB_WIDTHS.end()),
        );
        if self.column_limit != limit {
            self.column_limit = limit;
            self.apply_width();
        }
    }

    pub(super) fn vertical_width(&self) -> i32 {
        if self.position == TabBarPosition::Top || self.mounted.is_none() {
            0
        } else {
            self.column_width.min(self.column_limit) + 6
        }
    }

    fn apply_width(&self) {
        let Some(ui) = &self.mounted else { return };
        let width = if self.position == TabBarPosition::Top {
            -1
        } else {
            self.column_width.min(self.column_limit)
        };
        unsafe { gtk_widget_set_size_request(ui.bar, super::dpi::px(width), -1) };
    }

    pub(super) fn set_position(&mut self, position: TabBarPosition) {
        if position == self.position {
            return;
        }
        let Some(ui) = &self.mounted else {
            self.position = position;
            return;
        };
        let vertical = position != TabBarPosition::Top;
        unsafe {
            if vertical != (self.position != TabBarPosition::Top) {
                let (orientation, horizontal_policy, vertical_policy) = if vertical {
                    (BOX_VERTICAL, POLICY_NEVER, POLICY_AUTOMATIC)
                } else {
                    (BOX_HORIZONTAL, POLICY_AUTOMATIC, POLICY_NEVER)
                };
                gtk_orientable_set_orientation(ui.bar, orientation);
                gtk_orientable_set_orientation(ui.strip, orientation);
                gtk_scrolled_window_set_policy(ui.scroll, horizontal_policy, vertical_policy);
                let style = gtk_widget_get_style_context(ui.bar);
                if vertical {
                    move_to(ui.add_button, ui.bar, 0, 1);
                    gtk_style_context_add_class(style, c"vertical-tabs".as_ptr());
                    move_to(ui.bar, self.content, 0, 0);
                } else {
                    move_to(ui.add_button, ui.strip, 0, -1);
                    gtk_style_context_remove_class(style, c"vertical-tabs".as_ptr());
                    move_to(ui.bar, self.title_slot, 1, 0);
                }
            }
            if vertical {
                let index = if position == TabBarPosition::Left {
                    0
                } else {
                    -1
                };
                if position == TabBarPosition::Left {
                    gtk_box_reorder_child(self.content, ui.bar, index);
                    gtk_box_reorder_child(self.content, ui.resize_edge, 1);
                } else {
                    gtk_box_reorder_child(self.content, ui.resize_edge, -1);
                    gtk_box_reorder_child(self.content, ui.bar, index);
                }
            }
        }
        self.resize = None;
        unsafe { gtk_widget_set_visible(ui.resize_edge, vertical.into()) };
        self.position = position;
        self.apply_width();
    }
}

pub(super) unsafe fn move_to(widget: *mut Widget, parent: *mut Widget, expand: i32, index: i32) {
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
    displayed_width: u16,
}

pub(super) unsafe fn resize_handle() -> *mut Widget {
    unsafe {
        let handle = gtk_event_box_new();
        style_class(handle, c"hayate-tab-resize");
        gtk_widget_set_no_show_all(handle, 1);
        gtk_widget_set_size_request(handle, super::dpi::px(7), -1);
        gtk_widget_set_tooltip_text(
            handle,
            crate::ui!(c"ドラッグしてタブの幅を変更", c"Drag to resize tabs").as_ptr(),
        );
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

pub(super) unsafe fn connect_sidebar_resize(handle: *mut Widget, data: *mut c_void) {
    unsafe {
        connect(handle, c"realize", resize_cursor as *const c_void, data);
        connect(
            handle,
            c"button-press-event",
            sidebar_resize_begin as *const c_void,
            data,
        );
    }
}

fn sidebar_pointer(state: &State) -> Option<(f64, bool)> {
    unsafe {
        let window = gtk_widget_get_window(state.window);
        let seat = gdk_display_get_default_seat(gtk_widget_get_display(state.window));
        if window.is_null() || seat.is_null() {
            return None;
        }
        let device = gdk_seat_get_pointer(seat);
        if device.is_null() {
            return None;
        }
        let (mut x, mut y, mut mask) = (0, 0, 0);
        gdk_window_get_device_position(window, device, &mut x, &mut y, &mut mask);
        Some((f64::from(x), mask & (1 << 8) != 0)) // GDK_BUTTON1_MASK
    }
}

extern "C" fn sidebar_resize_begin(
    handle: *mut Widget,
    event: *const GdkEvent,
    data: *mut c_void,
) -> c_int {
    let mut button = 0;
    if unsafe { gdk_event_get_button(event, &mut button) } == 0 || button != 1 {
        return 0;
    }
    callback(data, |state| {
        let Some((x, _)) = sidebar_pointer(state) else {
            return 0;
        };
        let width = state.agent.preferred_width();
        state.tab_bar.resize = Some(Resize {
            handle,
            root_x: x,
            width,
            displayed_width: width,
        });
        1
    })
}

pub(super) fn poll_sidebar_resize(state: &mut State) {
    let Some(handle) = state.agent.get().map(|panel| panel.resize_handle) else {
        return;
    };
    if !state
        .tab_bar
        .resize
        .as_ref()
        .is_some_and(|resize| resize.handle == handle)
    {
        return;
    }
    if unsafe { gtk_widget_get_visible(state.agent.root) == 0 } {
        state.tab_bar.resize = None;
        return;
    }
    if let Some((x, pressed)) = sidebar_pointer(state) {
        resize_to_pointer(state, handle, x);
        if pressed {
            return;
        }
    }
    state.tab_bar.resize = None;
    state.agent.save_width();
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
        let (width, displayed_width) = if state.tab_bar.position() == TabBarPosition::Top {
            (state.horizontal_tab_width, state.horizontal_tab_width)
        } else {
            let width = state.vertical_tab_width;
            (width, width.min(state.tab_bar.column_limit as u16))
        };
        state.tab_bar.resize = Some(Resize {
            handle,
            root_x,
            width,
            displayed_width,
        });
        1
    });
    // Claim the sequence before the title bar starts a window move.
    unsafe { gtk_gesture_set_state(gesture, 1) }; // GTK_EVENT_SEQUENCE_CLAIMED
}

fn apply_resize(state: &mut State, handle: *mut Widget, width: u16) {
    if state
        .agent
        .get()
        .is_some_and(|panel| handle == panel.resize_handle)
    {
        if state.agent.preferred_width() != width {
            state.agent.set_preferred_width(width);
        }
        return;
    }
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
    let (minimum, maximum, direction) = if state
        .agent
        .get()
        .is_some_and(|panel| handle == panel.resize_handle)
    {
        (290, state.agent_width_limit(), -1.0)
    } else {
        match state.tab_bar.position() {
            TabBarPosition::Top => (
                *HORIZONTAL_TAB_WIDTHS.start(),
                *HORIZONTAL_TAB_WIDTHS.end(),
                1.0,
            ),
            position => (
                *VERTICAL_TAB_WIDTHS.start(),
                state.tab_bar.column_limit as u16,
                if position == TabBarPosition::Right {
                    -1.0
                } else {
                    1.0
                },
            ),
        }
    };
    let original = start.width;
    let change = ((root_x - start.root_x) * direction / super::dpi::factor()).round();
    let width = if change == 0.0 {
        original
    } else {
        (f64::from(start.displayed_width) + change).clamp(f64::from(minimum), f64::from(maximum))
            as u16
    };
    apply_resize(state, handle, width);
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
        apply_resize(state, handle, width);
    }
}
