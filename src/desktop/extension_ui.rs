use std::{ffi::c_void, ptr};

use super::{Icon, State, callback, connect, ctext, gtk::*, session::Action, style_class};
use crate::extensions::registry::{Entry, Registry};

struct Consent {
    commands: super::engine::CommandSender,
    version: u64,
    request: crate::extensions::permissions::InstallRequest,
    final_warning: bool,
}

pub(super) fn request_permission(
    tab: &super::Tab,
    request: crate::extensions::permissions::InstallRequest,
) {
    let consent = Consent {
        commands: tab.commands.sender(),
        version: tab.version,
        request,
        final_warning: false,
    };
    unsafe { show_consent(gtk_widget_get_toplevel(tab.canvas), consent) }
}

unsafe fn show_consent(parent: *mut Widget, consent: Consent) {
    unsafe {
        let shell = super::modal::Dialog::new(
            parent,
            crate::ui!(c"拡張機能の権限", c"Extension permissions"),
        );
        let dialog = shell.widget;
        gtk_window_set_default_size(
            dialog,
            crate::desktop::dpi::px(520),
            crate::desktop::dpi::px(-1),
        );
        let content = shell.content;
        gtk_widget_set_margin_start(content, 16);
        gtk_widget_set_margin_end(content, 16);
        gtk_widget_set_margin_top(content, 16);
        let disclosure = if consent.final_warning {
            crate::ui_format!(
                "強い権限を要求しています。信頼できる拡張機能であることを確認してください。\n\n{}\n\n本当にインストールしますか？",
                "This extension requests powerful permissions. Make sure you trust it.\n\n{}\n\nAre you sure you want to install this extension?",
                consent.request.disclosure()
            )
        } else {
            consent.request.disclosure()
        };
        let label = gtk_label_new(ctext(&disclosure).as_ptr());
        gtk_label_set_line_wrap(label, 1);
        gtk_label_set_xalign(label, 0.0);
        if consent.final_warning {
            style_class(label, c"warning");
        }
        let scroll = gtk_scrolled_window_new(ptr::null_mut(), ptr::null_mut());
        gtk_scrolled_window_set_policy(scroll, POLICY_NEVER, POLICY_AUTOMATIC);
        let width = (gtk_widget_get_allocated_width(parent) - super::dpi::px(48))
            .clamp(super::dpi::px(220), super::dpi::px(480));
        let height = (gtk_widget_get_allocated_height(parent) - super::dpi::px(160))
            .clamp(super::dpi::px(100), super::dpi::px(330));
        gtk_window_set_default_size(dialog, width, height);
        gtk_scrolled_window_set_min_content_height(scroll, crate::desktop::dpi::px(90));
        gtk_container_add(scroll, label);
        gtk_box_pack_start(content, scroll, 1, 1, 8);
        shell.button(crate::ui!(c"キャンセル", c"Cancel"), -6);
        shell.button(crate::ui!(c"許可して続行", c"Allow and continue"), -3);
        shell.default(-6);
        shell.on_response(consent_response, Box::into_raw(Box::new(consent)).cast());
        gtk_widget_show_all(dialog);
    }
}

extern "C" fn consent_response(dialog: *mut Widget, response: i32, data: *mut c_void) {
    unsafe {
        let mut consent = *Box::from_raw(data.cast::<Consent>());
        let approved = response == -3;
        if approved && !consent.final_warning && consent.request.permissions.powerful() {
            consent.final_warning = true;
            let parent = gtk_window_get_transient_for(dialog);
            // The second warning is independent of the first dialog's lifetime.
            show_consent(parent, consent);
        } else {
            let _ = consent.commands.send(super::Command::ConfirmExtension {
                version: consent.version,
                approved,
            });
        }
        gtk_widget_destroy(dialog);
    }
}

#[derive(Default)]
pub(super) struct Widgets {
    pub(super) button: *mut Widget,
    pub(super) popover: *mut Widget,
    panel: *mut Widget,
    actions: Vec<(*mut Widget, Entry)>,
}

impl Widgets {
    pub(super) fn release(&mut self) {
        if !self.button.is_null() {
            unsafe {
                gtk_widget_destroy(self.popover);
                gtk_widget_destroy(self.button);
            }
            *self = Self::default();
        }
    }

    pub(super) unsafe fn new(toolbar: *mut Widget) -> Self {
        unsafe {
            let button = Icon::Extension.button(crate::desktop::icon::tip_extension());
            style_class(button, c"hayate-tool-button");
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
        if !self.popover.is_null() {
            unsafe { gtk_popover_popdown(self.popover) }
        }
    }

    pub(super) fn close_if_open(&self) -> bool {
        super::close_visible_panel(self.popover)
    }

    unsafe fn show(
        &mut self,
        window: *mut Widget,
        entries: Vec<Entry>,
        error: Option<&str>,
        data: *mut c_void,
    ) {
        unsafe {
            self.actions.clear();
            if !self.panel.is_null() {
                gtk_widget_destroy(self.panel);
            }
            let panel = gtk_box_new(BOX_VERTICAL, 6);
            let manage = action_button(crate::ui!(c"拡張機能を管理", c"Manage extensions"));
            gtk_box_pack_start(panel, manage, 0, 0, 0);
            connect(manage, c"clicked", manage_extensions as *const c_void, data);
            let scroll = gtk_scrolled_window_new(ptr::null_mut(), ptr::null_mut());
            gtk_scrolled_window_set_policy(scroll, POLICY_NEVER, POLICY_AUTOMATIC);
            let width = (gtk_widget_get_allocated_width(window) - super::dpi::px(48))
                .clamp(super::dpi::px(220), super::dpi::px(390));
            let height = (gtk_widget_get_allocated_height(window) - super::dpi::px(180))
                .clamp(super::dpi::px(90), super::dpi::px(230));
            gtk_widget_set_size_request(scroll, width, height);
            let list = gtk_box_new(BOX_VERTICAL, 4);
            if let Some(error) = error {
                gtk_box_pack_start(list, gtk_label_new(ctext(error).as_ptr()), 0, 0, 0);
            } else if entries.is_empty() {
                gtk_box_pack_start(
                    list,
                    gtk_label_new(
                        crate::ui!(
                            c"インストール済みの拡張機能はありません。",
                            c"No extensions installed."
                        )
                        .as_ptr(),
                    ),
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
                    crate::ui!(c"無効にする", c"Disable")
                } else {
                    crate::ui!(c"有効にする", c"Enable")
                };
                let toggle = action_button(title);
                gtk_box_pack_start(row, label, 1, 1, 0);
                gtk_box_pack_start(row, toggle, 0, 0, 0);
                gtk_box_pack_start(list, row, 0, 0, 0);
                connect(toggle, c"clicked", toggle_extension as *const c_void, data);
                self.actions.push((toggle, entry));
            }
            gtk_container_add(scroll, list);
            gtk_box_pack_start(panel, scroll, 1, 1, 0);
            let hint = gtk_label_new(
                crate::ui!(
                    c"表示中のページには再読み込み後に反映されます。",
                    c"Reload open pages to apply changes."
                )
                .as_ptr(),
            );
            gtk_label_set_line_wrap(hint, 1);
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
        state.navigate(Action::Address("hayate:extensions".into(), None));
        0
    });
}

fn registry(state: &State) -> Result<Registry, Box<dyn std::error::Error>> {
    Registry::open(state.extension_profile.as_deref().ok_or(crate::ui!(
        "プロファイルを開けません。",
        "Could not open the profile."
    ))?)
}

fn show(state: &mut State, data: *mut c_void, error: Option<String>) {
    match registry(state).and_then(|registry| Ok(registry.entries()?)) {
        Ok(entries) => unsafe {
            state
                .extension_widgets
                .show(state.window, entries, error.as_deref(), data)
        },
        Err(error) => unsafe {
            state
                .extension_widgets
                .show(state.window, Vec::new(), Some(&error.to_string()), data)
        },
    }
}

pub(super) extern "C" fn open(_button: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        if state.modules.extensions && !state.extension_widgets.close_if_open() {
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
                Err(crate::ui!("拡張機能が登録されていません。", "Extension not installed.").into())
            }
        });
        show(state, data, result.err().map(|error| error.to_string()));
        0
    });
}
