use std::ptr;

use crate::browser::settings::TabBarPosition;

use super::{gtk::*, icon::Icon, style_class};

pub(super) struct Widgets {
    bar: *mut Widget,
    title_slot: *mut Widget,
    content: *mut Widget,
    scroll: *mut Widget,
    pub(super) strip: *mut Widget,
    pub(super) add_button: *mut Widget,
    pub(super) search_button: *mut Widget,
    position: TabBarPosition,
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
            let strip = gtk_box_new(BOX_HORIZONTAL, 0);
            let add_button = Icon::Add.button(c"新しいタブ (Ctrl+T)");
            let search_button = Icon::Next.button(c"タブを検索 (Ctrl+Shift+A)");
            gtk_widget_set_name(bar, c"hayate-tabs".as_ptr());
            gtk_widget_set_name(scroll, c"hayate-tab-strip".as_ptr());
            gtk_widget_set_name(add_button, c"hayate-new-tab".as_ptr());
            style_class(search_button, c"hayate-tool-button");
            gtk_scrolled_window_set_policy(scroll, POLICY_AUTOMATIC, POLICY_NEVER);
            gtk_box_pack_start(strip, add_button, 0, 0, 0);
            gtk_container_add(scroll, strip);
            gtk_box_pack_start(bar, scroll, 1, 1, 0);
            gtk_box_pack_start(bar, search_button, 0, 0, 0);
            gtk_box_pack_start(title_slot, bar, 1, 1, 0);
            gtk_box_pack_start(title_slot, drag_space, 0, 0, 0);
            Self {
                bar,
                title_slot,
                content,
                scroll,
                strip,
                add_button,
                search_button,
                position: TabBarPosition::Top,
            }
        }
    }

    pub(super) fn position(&self) -> TabBarPosition {
        self.position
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
                    // Keep the button below the scrolling tabs and above tab search.
                    move_to(self.add_button, self.bar, 0, 1);
                    move_to(self.bar, self.content, 0, 0);
                } else {
                    gtk_style_context_remove_class(style, c"vertical-tabs".as_ptr());
                    move_to(self.add_button, self.strip, 0, -1);
                    move_to(self.bar, self.title_slot, 1, 0);
                }
            }
            if vertical {
                let index = if position == TabBarPosition::Left {
                    0
                } else {
                    -1
                };
                gtk_box_reorder_child(self.content, self.bar, index);
            }
        }
        self.position = position;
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
