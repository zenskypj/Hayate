//! Apply the same policy during window creation and live profile changes.
use super::{State, gtk::*};
use crate::browser::settings::BookmarksBar;

impl State {
    pub(super) fn show_tabs(&self) -> bool {
        self.modules.tabs || self.tabs.len() > 1
    }

    // Reuse the live entry, its completion model and the existing signal handlers.
    fn place_toolbar(&mut self, compact: bool) {
        let parent = if compact {
            self.tab_bar.title_slot
        } else {
            self.layout
        };
        unsafe {
            if gtk_widget_get_parent(self.toolbar) == parent {
                return;
            }
            let editing = gtk_window_get_focus(self.window) == self.address;
            self.dismiss_popovers();
            super::tab_bar::move_to(
                self.toolbar,
                parent,
                compact.into(),
                if compact { -1 } else { 0 },
            );
            let hold = g_object_ref(self.omnibox.cast());
            gtk_container_remove(self.address_slot, self.omnibox);
            if compact {
                gtk_entry_set_width_chars(self.address, 8);
                gtk_entry_set_max_width_chars(self.address, 56);
                gtk_box_set_center_widget(self.address_slot, self.omnibox);
            } else {
                gtk_entry_set_max_width_chars(self.address, -1);
                gtk_entry_set_width_chars(self.address, 12);
                gtk_box_pack_start(self.address_slot, self.omnibox, 1, 1, 0);
            }
            g_object_unref(hold);
            gtk_entry_set_alignment(self.address, if compact && !editing { 0.5 } else { 0.0 });
            if editing {
                gtk_widget_grab_focus(self.address);
            }
        }
    }

    pub(super) fn sync_modules(&mut self) {
        let modules = self.modules;
        self.dismiss_context_menus();
        self.menu_widgets.configure(modules);
        #[cfg(any(target_os = "linux", windows))]
        self.sync_capture_modules();
        if !modules.fullscreen && self.fullscreen {
            self.toggle_fullscreen();
        }
        for tab in &mut self.tabs {
            if !modules.autoscroll {
                tab.stop_autoscroll();
            }
            if !modules.webrtc {
                tab.rtc_host = None;
                tab.rtc_activation = None;
            }
        }
        if !modules.tabs || !modules.split || self.split_crosses_workspaces() {
            self.end_split();
        }
        self.shown_tab = None;
        let show_tabs = self.show_tabs();
        if !modules.tab_search || !modules.tabs {
            if let Some(search) = self.tab_search.take() {
                unsafe {
                    gtk_widget_destroy(search.popover);
                }
            }
        }
        if !show_tabs {
            self.hide_tab_preview();
            self.sync_tab_container(false);
        }
        self.tab_bar
            .configure(show_tabs, modules, self.tools, self.callbacks);
        if show_tabs {
            self.sync_tab_container(true);
        }
        self.place_toolbar(!show_tabs);
        if !modules.menu {
            self.menu_widgets.close_if_open();
        }
        if !modules.extensions {
            self.extension_widgets.release();
        } else if self.extension_widgets.button.is_null() {
            unsafe {
                self.extension_widgets = super::extension_ui::Widgets::new(self.tools);
                gtk_box_reorder_child(self.tools, self.extension_widgets.button, 0);
                self.extension_widgets.connect(self.callbacks);
                gtk_widget_show_all(self.extension_widgets.button);
            }
        }
        if modules.downloads && self.downloads.button.is_null() {
            unsafe {
                self.downloads = super::download_ui::Downloads::new(self.tools);
                gtk_box_reorder_child(self.tools, self.downloads.button, modules.extensions.into());
                self.downloads.connect(self.callbacks);
                gtk_widget_show_all(self.downloads.button);
            }
        }
        if !modules.find {
            if self.find_open {
                self.close_find();
            }
            if let Some(widgets) = self.find_widgets.take() {
                unsafe {
                    gtk_widget_destroy(widgets.bar);
                }
                self.find_query = String::new();
            }
        }
        if !modules.passwords {
            for tab in &mut self.tabs {
                tab.credential_draft = None;
            }
        }
        if !modules.restore || !modules.tabs {
            self.restore = None;
        }
        unsafe {
            for (widget, visible) in [
                (self.back, modules.navigation),
                (self.forward, modules.navigation),
                (self.reload, modules.reload),
                (self.menu_widgets.button, modules.menu),
                (self.settings_button, !modules.menu),
                (self.home_button, !modules.menu),
                (
                    self.password_button,
                    modules.passwords && !super::is_private(),
                ),
            ] {
                gtk_widget_set_visible(widget, visible.into());
            }
        }
        self.downloads.configure_history(
            modules.downloads && modules.download_history,
            &self.library,
            self.callbacks,
        );
        if !modules.downloads && !self.downloads.active() {
            self.downloads.release();
        }
        self.fit_downloads_button();
        self.library_widgets.configure(
            modules,
            self.bookmarks_bar != BookmarksBar::Never,
            self.layout,
            self.toolbar,
            self.callbacks,
        );
    }
}

impl State {
    // Settings are shared, but the user chooses which page to keep in each window.
    // No other window is borrowed while the modal GTK loop is running.
    pub(super) fn choose_single_page(&mut self, settings: &mut super::Settings) {
        if !self.modules.tabs || settings.modules.tabs || self.tabs.len() <= 1 {
            return;
        }
        let windows = super::WINDOWS.with(|all| all.borrow().len().max(1));
        let protected = self.downloads.active()
            || self
                .tabs
                .iter()
                .any(|tab| tab.settings_changed || tab.rtc_host.is_some() || tab.editor.is_some());
        let (response, keep) = unsafe {
            let dialog = super::modal::Dialog::new(
                self.window,
                crate::ui!(c"単一ページへの切り替え", c"Switch to single-page mode"),
            );
            dialog.button(crate::ui!(c"タブをオンに戻す", c"Turn tabs back on"), -6);
            dialog.button(crate::ui!(c"自分で整理する", c"Manage manually"), 1);
            if !protected {
                dialog.destructive(crate::ui!(c"ほかのページを閉じる", c"Close other pages"), 2);
            }
            dialog.default(1);
            let note = if protected {
                crate::ui!(
                    "入力や通話、転送などを保護するため、一括では閉じません。作業を終えてから、不要なページを個別に閉じてください。",
                    "To protect edits, calls and transfers, finish your work and close unneeded pages individually."
                )
            } else {
                crate::ui!(
                    "ほかのページを閉じると未保存の入力や通話が失われることがあります。「自分で整理する」なら、残り1ページになるまでタブを維持します。",
                    "Closing other pages may discard edits or end calls. Choose Manage manually to keep tabs until only one page remains."
                )
            };
            let text = crate::ui_format!(
                "タブの設定は同じプロファイルの全ウィンドウに反映されます（このプロセスで{windows}件）。ここで閉じる対象はこのウィンドウだけです。\n{note}\n\n残すページ",
                "Tab settings affect all windows in this profile ({windows} in this process). Only pages in this window will close.\n{note}\n\nPage to keep"
            );
            let message = gtk_label_new(super::ctext(&text).as_ptr());
            gtk_label_set_line_wrap(message, 1);
            gtk_label_set_max_width_chars(message, 46);
            gtk_label_set_xalign(message, 0.);
            let picker = gtk_combo_box_text_new();
            gtk_widget_set_tooltip_text(
                picker,
                crate::ui!(c"残すページ", c"Page to keep").as_ptr(),
            );
            for (index, tab) in self.tabs.iter().enumerate() {
                let title = if tab.title.is_empty() {
                    &tab.committed
                } else {
                    &tab.title
                };
                let title: String = title
                    .chars()
                    .filter(|ch| !ch.is_control())
                    .take(36)
                    .collect();
                let label = format!("{}  {title}", index + 1);
                gtk_combo_box_text_append_text(picker, super::ctext(&label).as_ptr());
            }
            gtk_combo_box_set_active(picker, self.current().unwrap_or(0) as i32);
            for widget in [message, picker] {
                gtk_widget_set_margin_start(widget, 16);
                gtk_widget_set_margin_end(widget, 16);
                gtk_widget_set_margin_top(widget, 12);
                gtk_widget_set_margin_bottom(widget, 12);
                gtk_box_pack_start(dialog.content, widget, 0, 0, 0);
            }
            let response = dialog.run();
            let keep = gtk_combo_box_get_active(picker) as usize;
            gtk_widget_destroy(dialog.widget);
            (response, keep)
        };
        // A different window can cancel or save another configuration meanwhile.
        if super::settings_stamp(self.settings_path.as_deref()) != self.settings_stamp {
            *settings = super::Settings::load();
            return;
        }
        if !matches!(response, 1 | 2) || keep >= self.tabs.len() {
            settings.modules.tabs = true;
            if let Err(error) = settings.try_save() {
                self.show_text_dialog(
                    crate::ui!(
                        c"タブの設定を保存できません",
                        c"Could not save tab settings"
                    ),
                    &error.to_string(),
                );
            }
            return;
        }
        self.select_tab(keep);
        if response == 2 && !protected {
            self.modules.reopen &= settings.modules.reopen;
            for index in (0..self.tabs.len()).rev() {
                if index != keep {
                    self.close_at(index);
                }
            }
        }
    }
}
