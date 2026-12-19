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
            unsafe {
                self.extension_widgets.popdown();
            }
        }
        if !modules.find && self.find_open {
            self.close_find();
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
                (self.extension_widgets.button, modules.extensions),
            ] {
                gtk_widget_set_visible(widget, visible.into());
            }
        }
        self.downloads.configure_history(
            modules.downloads && modules.download_history,
            &self.library,
            self.callbacks,
        );
        self.fit_downloads_button();
        self.library_widgets
            .configure(modules, self.bookmarks_bar != BookmarksBar::Never);
    }
}
