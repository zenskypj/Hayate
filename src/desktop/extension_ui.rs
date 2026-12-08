use std::{ffi::c_void, ptr};

use super::{Icon, State, callback, connect, ctext, gtk::*, session::Action, style_class};
use crate::extensions::registry::{Entry, Registry};

pub(super) struct Widgets {
    button: *mut Widget,
    pub(super) popover: *mut Widget,
    panel: *mut Widget,
    actions: Vec<(*mut Widget, Entry)>,
}

impl Widgets {
    pub(super) unsafe fn new(toolbar: *mut Widget) -> Self {
        unsafe {
            let button = Icon::Extension.button(c"拡張機能");
            style_class(button, c"kaze-tool-button");
            gtk_box_pack_start(toolbar, button, 0, 0, 0);
            let popover = gtk_popover_new(button);
            gtk_popover_set_modal(popover, 0);
            Self {
                button,
                popover,
                panel: ptr::null_mut(),
                actions: Vec::new(),
            }
        }
    }

    pub(super) unsafe fn connect(&self, data: *mut c_void) {
        unsafe { connect(self.button, c"clicked", open as *const c_void, data) }
    }

    pub(super) unsafe fn popdown(&self) {
        unsafe { gtk_popover_popdown(self.popover) }
    }

    pub(super) fn close_if_open(&self) -> bool {
        super::close_visible_panel(self.popover)
    }

    unsafe fn show(&mut self, entries: Vec<Entry>, error: Option<&str>, data: *mut c_void) {
        unsafe {
            self.actions.clear();
            if !self.panel.is_null() {
                gtk_widget_destroy(self.panel);
            }
            let panel = gtk_box_new(BOX_VERTICAL, 6);
            let manage = gtk_button_new_with_label(c"拡張機能を管理".as_ptr());
            gtk_box_pack_start(panel, manage, 0, 0, 0);
            connect(manage, c"clicked", manage_extensions as *const c_void, data);
            let scroll = gtk_scrolled_window_new(ptr::null_mut(), ptr::null_mut());
            gtk_scrolled_window_set_policy(scroll, POLICY_NEVER, POLICY_AUTOMATIC);
            gtk_widget_set_size_request(scroll, 390, 230);
            let list = gtk_box_new(BOX_VERTICAL, 4);
            if let Some(error) = error {
                gtk_box_pack_start(list, gtk_label_new(ctext(error).as_ptr()), 0, 0, 0);
            } else if entries.is_empty() {
                gtk_box_pack_start(
                    list,
                    gtk_label_new(c"インストール済みの拡張機能はありません。".as_ptr()),
                    0,
                    0,
                    0,
                );
            }
            for entry in entries {
                let row = gtk_box_new(BOX_HORIZONTAL, 6);
                let store = if entry.store == "chrome" {
                    "Chrome Web Store"
                } else {
                    "Firefox Add-ons"
                };
                let name = ctext(&format!("{} {} · {store}", entry.name, entry.version));
                let label = gtk_label_new(name.as_ptr());
                gtk_label_set_ellipsize(label, 3);
                gtk_widget_set_tooltip_text(label, name.as_ptr());
                let title = if entry.enabled {
                    c"無効にする"
                } else {
                    c"有効にする"
                };
                let toggle = gtk_button_new_with_label(title.as_ptr());
                gtk_box_pack_start(row, label, 1, 1, 0);
                gtk_box_pack_start(row, toggle, 0, 0, 0);
                gtk_box_pack_start(list, row, 0, 0, 0);
                connect(toggle, c"clicked", toggle_extension as *const c_void, data);
                self.actions.push((toggle, entry));
            }
            gtk_container_add(scroll, list);
            gtk_box_pack_start(panel, scroll, 1, 1, 0);
            let hint = gtk_label_new(c"表示中のページには再読み込み後に反映されます。".as_ptr());
            gtk_box_pack_start(panel, hint, 0, 0, 0);
            gtk_container_add(self.popover, panel);
            self.panel = panel;
            gtk_widget_show_all(panel);
            gtk_popover_popup(self.popover);
        }
    }
}

extern "C" fn manage_extensions(_button: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        state.dismiss_popovers();
        state.navigate(Action::Address("kaze:extensions".into(), None));
        0
    });
}

fn registry(state: &State) -> Result<Registry, Box<dyn std::error::Error>> {
    Registry::open(
        state
            .extension_profile
            .as_deref()
            .ok_or("プロファイルを開けません。")?,
    )
}

fn show(state: &mut State, data: *mut c_void, error: Option<String>) {
    match registry(state).and_then(|registry| Ok(registry.entries()?)) {
        Ok(entries) => unsafe {
            state
                .extension_widgets
                .show(entries, error.as_deref(), data)
        },
        Err(error) => unsafe {
            state
                .extension_widgets
                .show(Vec::new(), Some(&error.to_string()), data)
        },
    }
}

extern "C" fn open(_button: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        if !state.extension_widgets.close_if_open() {
            state.dismiss_popovers();
            show(state, data, None);
        }
        0
    });
}

extern "C" fn toggle_extension(button: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        let Some((_, entry)) = state
            .extension_widgets
            .actions
            .iter()
            .find(|(widget, _)| *widget == button)
        else {
            return 0;
        };
        let result = registry(state).and_then(|mut registry| {
            if registry.set_enabled(&entry.store, &entry.id, !entry.enabled)? {
                Ok(())
            } else {
                Err("拡張機能が登録されていません。".into())
            }
        });
        show(state, data, result.err().map(|error| error.to_string()));
        0
    });
}
