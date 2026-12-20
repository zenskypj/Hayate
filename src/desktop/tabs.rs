//! Tab-only GTK objects are created on demand. The live page surface moves
//! between the single-page host and a notebook slot without reloading.
use super::{
    Icon, State, Tab, connect, dpi, drag_ui, gtk::*, style_class, tab_bar, tab_closed, tab_menu,
    tab_selected,
};
use std::{
    ffi::{c_int, c_void},
    ptr,
};

pub(super) struct PageWidgets {
    pub(super) slot: *mut Widget,
    pub(super) header: *mut Widget,
    pub(super) selector: *mut Widget,
    pub(super) closer: *mut Widget,
    pub(super) resize_handle: *mut Widget,
    pub(super) label: *mut Widget,
    pub(super) favicon: *mut Widget,
    pub(super) fallback_icon: *mut Widget,
}

impl PageWidgets {
    pub(super) unsafe fn attach(
        notebook: *mut Widget,
        strip: *mut Widget,
        surface: *mut Widget,
        callbacks: *mut c_void,
        index: c_int,
    ) -> Self {
        unsafe {
            let header = gtk_box_new(BOX_HORIZONTAL, 2);
            let selector = gtk_button_new();
            let resize_handle = tab_bar::resize_handle();
            tab_bar::connect_resize(resize_handle, callbacks);
            let closer =
                Icon::Close.button(crate::ui!(c"タブを閉じる (Ctrl+W)", c"Close tab (Ctrl+W)"));
            let label = gtk_label_new(crate::ui!(c"新しいタブ", c"New tab").as_ptr());
            style_class(header, c"hayate-tab");
            style_class(selector, c"hayate-tab-button");
            style_class(closer, c"hayate-tab-close");
            gtk_label_set_xalign(label, 0.0);
            gtk_label_set_ellipsize(label, 3);
            gtk_label_set_max_width_chars(label, 18);
            gtk_label_set_width_chars(label, 6);
            let details = gtk_box_new(BOX_HORIZONTAL, 6);
            let favicon = gtk_image_new();
            let fallback_icon = Icon::Tab.image(16);
            for icon in [favicon, fallback_icon] {
                gtk_widget_set_no_show_all(icon, 1);
                gtk_widget_set_size_request(icon, dpi::px(16), dpi::px(16));
                gtk_box_pack_start(details, icon, 0, 0, 0);
            }
            gtk_widget_set_visible(fallback_icon, 1);
            gtk_box_pack_start(details, label, 1, 1, 0);
            gtk_container_add(selector, details);
            drag_ui::connect_tab(selector, callbacks);
            gtk_box_pack_start(header, selector, 1, 1, 0);
            gtk_box_pack_start(header, closer, 0, 0, 0);
            gtk_box_pack_start(header, resize_handle, 0, 0, 0);
            gtk_box_pack_start(strip, header, 0, 0, 0);
            gtk_box_reorder_child(strip, header, index);
            connect(
                selector,
                c"clicked",
                tab_selected as *const c_void,
                callbacks,
            );
            gtk_widget_add_events(selector, BUTTON_PRESS_MASK);
            connect(
                selector,
                c"button-press-event",
                tab_menu::press as *const c_void,
                callbacks,
            );
            connect(
                selector,
                c"popup-menu",
                tab_menu::keyboard as *const c_void,
                callbacks,
            );
            connect(closer, c"clicked", tab_closed as *const c_void, callbacks);
            let slot = gtk_box_new(BOX_HORIZONTAL, 0);
            if gtk_widget_get_parent(surface).is_null() {
                gtk_box_pack_start(slot, surface, 1, 1, 0);
            } else {
                tab_bar::move_to(surface, slot, 1, 0);
            }
            gtk_notebook_append_page(notebook, slot, ptr::null_mut());
            gtk_widget_show_all(header);
            gtk_widget_show_all(slot);
            Self {
                header,
                selector,
                closer,
                resize_handle,
                label,
                favicon,
                fallback_icon,
                slot,
            }
        }
    }
}

impl Tab {
    pub(super) fn tab_ui(&self) -> &PageWidgets {
        self.ui
            .as_ref()
            .expect("tab operation requires mounted tab widgets")
    }
}

impl State {
    pub(super) fn sync_tab_container(&mut self, enabled: bool) {
        if enabled == !self.notebook.is_null() {
            return;
        }
        debug_assert!(self.tabs.len() <= 1);
        unsafe {
            if enabled {
                self.notebook = gtk_notebook_new();
                gtk_notebook_set_show_tabs(self.notebook, 0);
                gtk_notebook_set_show_border(self.notebook, 0);
                gtk_box_pack_start(self.page_host, self.notebook, 1, 1, 0);
                if let Some(tab) = self.tabs.first_mut() {
                    tab.ui = Some(PageWidgets::attach(
                        self.notebook,
                        self.tab_bar.strip(),
                        tab.surface,
                        tab.callback_target.pointer(),
                        0,
                    ));
                    tab.title_width = (18, -1);
                    tab.update_tab_label();
                    let icon = tab.icon_rgba.take();
                    tab.set_tab_icon(icon);
                }
                gtk_widget_set_visible(self.notebook, 1);
            } else {
                if let Some(tab) = self.tabs.first_mut() {
                    tab_bar::move_to(tab.surface, self.page_host, 1, 0);
                    tab.ui = None;
                }
                gtk_widget_destroy(self.notebook);
                self.notebook = ptr::null_mut();
            }
        }
    }
}
