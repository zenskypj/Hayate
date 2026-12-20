//! Hayate window chrome and actions. Only file pickers use native dialogs.
use std::{
    cell::{Cell, RefCell},
    ffi::{CStr, c_int, c_void},
    ptr,
};

use super::{connect, gtk::*, style_class};

type Handler = extern "C" fn(*mut Widget, c_int, *mut c_void);
const KEY: &CStr = c"hayate-dialog";
const CANCEL: i32 = -6;

struct Response {
    handler: Cell<Option<(Handler, *mut c_void)>>,
    event_loop: Cell<*mut c_void>,
    result: Cell<i32>,
}

unsafe extern "C" fn release(data: *mut c_void) {
    unsafe { drop(Box::from_raw(data.cast::<Response>())) };
}

pub(super) unsafe fn respond(window: *mut Widget, value: i32) {
    unsafe {
        let state = &*g_object_get_data(window, KEY.as_ptr()).cast::<Response>();
        if let Some((handler, data)) = state.handler.get() {
            // The handler may destroy the window and its response state.
            handler(window, value, data);
        } else if !state.event_loop.get().is_null() {
            state.result.set(value);
            g_main_loop_quit(state.event_loop.get());
        }
    }
}

extern "C" fn clicked(button: *mut Widget, data: *mut c_void) {
    unsafe { respond(gtk_widget_get_toplevel(button), data as isize as i32) }
}

extern "C" fn close(window: *mut Widget, _: *const GdkEvent, _: *mut c_void) -> c_int {
    unsafe { respond(window, CANCEL) };
    1
}

extern "C" fn key(window: *mut Widget, event: *const GdkEvent, data: *mut c_void) -> c_int {
    let mut key = 0;
    if unsafe { gdk_event_get_keyval(event, &mut key) } != 0 && key == 0xff1b {
        return close(window, event, data);
    }
    0
}

// Like other desktop widgets, the caller owns the toplevel until gtk_widget_destroy.
pub(super) struct Dialog {
    pub widget: *mut Widget,
    pub content: *mut Widget,
    footer: *mut Widget,
    buttons: RefCell<Vec<(i32, *mut Widget)>>,
}

impl Dialog {
    pub fn new(parent: *mut Widget, title: &CStr) -> Self {
        unsafe {
            let widget = gtk_window_new(TOPLEVEL);
            gtk_window_set_title(widget, title.as_ptr());
            gtk_window_set_transient_for(widget, parent);
            gtk_window_set_modal(widget, 1);
            gtk_window_set_position(widget, 4); // GTK_WIN_POS_CENTER_ON_PARENT
            gtk_window_set_default_size(
                widget,
                (gtk_widget_get_allocated_width(parent) - super::dpi::px(32))
                    .clamp(super::dpi::px(320), super::dpi::px(460)),
                -1,
            );
            style_class(widget, c"hayate-modal");
            let state = Box::new(Response {
                handler: Cell::new(None),
                event_loop: Cell::new(ptr::null_mut()),
                result: Cell::new(CANCEL),
            });
            g_object_set_data_full(
                widget,
                KEY.as_ptr(),
                Box::into_raw(state).cast(),
                Some(release),
            );
            connect(
                widget,
                c"delete-event",
                close as *const c_void,
                ptr::null_mut(),
            );
            connect(
                widget,
                c"key-press-event",
                key as *const c_void,
                ptr::null_mut(),
            );

            let bar = gtk_box_new(BOX_HORIZONTAL, 10);
            style_class(bar, c"hayate-modal-bar");
            let brand = gtk_label_new(c"Hayate".as_ptr());
            style_class(brand, c"hayate-modal-brand");
            let heading = gtk_label_new(title.as_ptr());
            gtk_label_set_xalign(heading, 0.0);
            gtk_label_set_ellipsize(heading, 3);
            gtk_widget_set_tooltip_text(heading, title.as_ptr());
            let dismiss = action_button(c"×");
            style_class(dismiss, c"hayate-modal-close");
            gtk_widget_set_tooltip_text(
                dismiss,
                crate::ui!(c"閉じる (Esc)", c"Close (Esc)").as_ptr(),
            );
            atk_object_set_name(
                gtk_widget_get_accessible(dismiss),
                crate::ui!(c"閉じる", c"Close").as_ptr(),
            );
            connect(
                dismiss,
                c"clicked",
                clicked as *const c_void,
                CANCEL as isize as *mut c_void,
            );
            gtk_box_pack_start(bar, brand, 0, 0, 0);
            gtk_box_pack_start(bar, heading, 1, 1, 0);
            gtk_box_pack_start(bar, dismiss, 0, 0, 0);
            gtk_window_set_titlebar(widget, bar);
            gtk_widget_show_all(bar);

            let body = gtk_box_new(BOX_VERTICAL, 0);
            gtk_container_add(widget, body);
            let content = gtk_box_new(BOX_VERTICAL, 3);
            gtk_box_pack_start(body, content, 1, 1, 0);
            let footer = gtk_flow_box_new();
            gtk_flow_box_set_selection_mode(footer, 0);
            gtk_flow_box_set_min_children_per_line(footer, 1);
            style_class(footer, c"hayate-modal-actions");
            gtk_box_pack_start(body, footer, 0, 0, 0);
            Self {
                widget,
                content,
                footer,
                buttons: RefCell::new(Vec::new()),
            }
        }
    }

    pub fn button(&self, label: &CStr, response: i32) -> *mut Widget {
        unsafe {
            let button = action_button(label);
            gtk_widget_set_can_default(button, 1);
            gtk_flow_box_insert(self.footer, button, -1);
            gtk_widget_set_can_focus(gtk_widget_get_parent(button), 0);
            connect(
                button,
                c"clicked",
                clicked as *const c_void,
                response as isize as *mut c_void,
            );
            self.buttons.borrow_mut().push((response, button));
            gtk_flow_box_set_max_children_per_line(
                self.footer,
                self.buttons.borrow().len().min(4) as u32,
            );
            button
        }
    }

    pub fn destructive(&self, label: &CStr, response: i32) -> *mut Widget {
        let button = self.button(label, response);
        unsafe { style_class(button, c"destructive-action") };
        button
    }

    pub fn default(&self, response: i32) {
        if let Some((_, button)) = self.buttons.borrow().iter().find(|(id, _)| *id == response) {
            unsafe { gtk_widget_grab_default(*button) };
        }
    }

    pub fn on_response(&self, handler: Handler, data: *mut c_void) {
        unsafe {
            let state = &*g_object_get_data(self.widget, KEY.as_ptr()).cast::<Response>();
            state.handler.set(Some((handler, data)));
        }
    }

    pub fn run(&self) -> i32 {
        unsafe {
            let state = &*g_object_get_data(self.widget, KEY.as_ptr()).cast::<Response>();
            let event_loop = g_main_loop_new(ptr::null_mut(), 0);
            state.result.set(CANCEL);
            state.event_loop.set(event_loop);
            gtk_widget_show_all(self.widget);
            g_main_loop_run(event_loop);
            state.event_loop.set(ptr::null_mut());
            g_main_loop_unref(event_loop);
            state.result.get()
        }
    }
}
