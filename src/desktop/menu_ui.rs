//! Two-level browser menu with compact sections for common actions.

use std::{
    cell::Cell,
    ffi::{CStr, c_int, c_void},
    ptr,
};

use super::{Icon, callback, connect, ctext, gtk::*, session::Action, style_class};

type Handler = *const c_void;

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
enum Panel {
    Main,
    Tabs,
    Bookmarks,
    Tools,
}

impl Panel {
    fn name(self) -> &'static CStr {
        match self {
            Self::Main => c"main",
            Self::Tabs => c"tabs",
            Self::Bookmarks => c"bookmarks",
            Self::Tools => c"tools",
        }
    }
}

pub(super) struct Widgets {
    pub(super) button: *mut Widget,
    pub(super) popover: *mut Widget,
    pub(super) zoom_reset: *mut Widget,
    scroll: *mut Widget,
    stack: *mut Widget,
    panel: Cell<Panel>,
    entries: Vec<(*mut Widget, Handler)>,
    branches: [(*mut Widget, Panel); 3],
    first: [*mut Widget; 4],
    bookmarks_bar_label: *mut Widget,
    bookmarks_bar_row: *mut Widget,
}

impl Widgets {
    pub(super) unsafe fn new(toolbar: *mut Widget) -> Self {
        unsafe {
            let button = Icon::More.button(c"ブラウザメニュー (Alt+F)");
            style_class(button, c"hayate-tool-button");
            gtk_box_pack_start(toolbar, button, 0, 0, 0);

            let popover = gtk_popover_new(button);
            gtk_popover_set_modal(popover, 0);
            gtk_widget_set_name(popover, c"hayate-menu".as_ptr());
            let scroll = gtk_scrolled_window_new(ptr::null_mut(), ptr::null_mut());
            gtk_scrolled_window_set_policy(scroll, POLICY_NEVER, POLICY_AUTOMATIC);
            gtk_scrolled_window_set_propagate_natural_height(scroll, 1);
            gtk_container_add(popover, scroll);
            let stack = gtk_stack_new();
            gtk_stack_set_homogeneous(stack, 0);
            gtk_container_add(scroll, stack);
            let main = gtk_box_new(BOX_VERTICAL, 2);
            gtk_stack_add_named(stack, main, Panel::Main.name().as_ptr());

            let mut entries = Vec::new();
            let mut add_action = |parent, icon, label, shortcut, handler| {
                let (row, _) = menu_row(icon, label, shortcut, false);
                gtk_box_pack_start(parent, row, 0, 0, 0);
                entries.push((row, handler));
                row
            };
            let first_main = add_action(
                main,
                Icon::Add,
                "新しいタブ",
                "Ctrl+T",
                menu_new_tab as Handler,
            );
            add_action(
                main,
                Icon::Add,
                "新しいウィンドウ",
                "Ctrl+N",
                menu_new_window as Handler,
            );
            add_action(
                main,
                Icon::Tab,
                "新しいプライベートウィンドウ",
                "Ctrl+Shift+N",
                menu_private_window as Handler,
            );
            let tabs = branch(main, Icon::Tab, "タブの管理");
            divider(main);
            add_action(
                main,
                Icon::History,
                "履歴",
                "Ctrl+H",
                menu_history as Handler,
            );
            let bookmarks = branch(main, Icon::Bookmarks, "ブックマーク");
            add_action(
                main,
                Icon::Download,
                "ダウンロード",
                "Ctrl+J",
                menu_downloads as Handler,
            );
            divider(main);

            let zoom = gtk_box_new(BOX_HORIZONTAL, 3);
            style_class(zoom, c"hayate-menu-zoom");
            let zoom_label = gtk_label_new(c"ズーム".as_ptr());
            gtk_label_set_xalign(zoom_label, 0.0);
            gtk_box_pack_start(zoom, zoom_label, 1, 1, 0);
            let zoom_out = Icon::Remove.button(c"ページを縮小 (Ctrl+-)");
            let zoom_reset = gtk_button_new_with_label(c"100%".as_ptr());
            gtk_widget_set_size_request(zoom_reset, crate::desktop::dpi::px(54), -1);
            gtk_widget_set_tooltip_text(
                zoom_reset,
                c"サイトの倍率を既定値に戻す (Ctrl+0)".as_ptr(),
            );
            let zoom_in = Icon::Add.button(c"ページを拡大 (Ctrl++)");
            let fullscreen = Icon::Fullscreen.button(c"全画面表示を切り替え (F11)");
            gtk_box_pack_start(main, zoom, 0, 0, 0);
            let tools = branch(main, Icon::Find, "ページの操作");
            divider(main);
            add_action(
                main,
                Icon::History,
                "閲覧データを消去",
                "Ctrl+Shift+Delete",
                menu_clear_data as Handler,
            );
            add_action(
                main,
                Icon::Extension,
                "拡張機能",
                "",
                super::extension_ui::open as Handler,
            );
            add_action(main, Icon::Settings, "設定", "", menu_settings as Handler);
            add_action(
                main,
                Icon::Info,
                "ソフトウェア情報",
                "",
                menu_software_info as Handler,
            );
            add_action(
                main,
                Icon::Logout,
                "ウィンドウを閉じる",
                "",
                menu_close_window as Handler,
            );

            let (tab_panel, tab_back) = subpanel(stack, Panel::Tabs, "タブの管理");
            add_action(
                tab_panel,
                Icon::Tab,
                "タブを検索",
                "Ctrl+Shift+A",
                menu_tab_search as Handler,
            );
            add_action(
                tab_panel,
                Icon::History,
                "閉じたタブを開き直す",
                "Ctrl+Shift+T",
                menu_reopen_tab as Handler,
            );

            add_action(
                tab_panel,
                Icon::Tab,
                "タスクマネージャー",
                "",
                menu_task_manager as Handler,
            );

            let (bookmark_panel, bookmark_back) = subpanel(stack, Panel::Bookmarks, "ブックマーク");
            add_action(
                bookmark_panel,
                Icon::Bookmarks,
                "ブックマークを管理",
                "Ctrl+Shift+O",
                menu_library as Handler,
            );
            divider(bookmark_panel);
            add_action(
                bookmark_panel,
                Icon::BookmarkAdded,
                "すべてのタブを登録",
                "Ctrl+Shift+D",
                menu_bookmark_tabs as Handler,
            );

            let (tools_panel, tools_back) = subpanel(stack, Panel::Tools, "ページの操作");
            add_action(
                tools_panel,
                Icon::Find,
                "ページ内検索",
                "Ctrl+F",
                menu_find as Handler,
            );
            add_action(
                tools_panel,
                Icon::Link,
                "アドレスをコピー",
                "",
                menu_copy_address as Handler,
            );
            divider(tools_panel);
            add_action(
                tools_panel,
                Icon::Install,
                "このサイトをアプリに追加",
                "",
                menu_install_app as Handler,
            );
            add_action(
                tools_panel,
                Icon::Extension,
                "サイトアプリを管理",
                "",
                menu_apps as Handler,
            );
            add_action(
                tools_panel,
                Icon::Settings,
                "開発者コンソール",
                "F12",
                menu_developer_console as Handler,
            );
            let (bookmarks_bar_row, bookmarks_bar_label) = menu_row(
                Icon::Bookmark,
                "ブックマークバーを表示",
                "Ctrl+Shift+B",
                false,
            );
            gtk_box_pack_start(bookmark_panel, bookmarks_bar_row, 0, 0, 0);
            entries.push((bookmarks_bar_row, menu_bookmarks_bar as Handler));

            for (control, handler) in [
                (zoom_out, super::zoom_out as Handler),
                (zoom_reset, super::reset_zoom as Handler),
                (zoom_in, super::zoom_in as Handler),
                (fullscreen, menu_fullscreen as Handler),
            ] {
                style_class(control, c"hayate-tool-button");
                gtk_box_pack_start(zoom, control, 0, 0, 0);
                entries.push((control, handler));
            }
            gtk_widget_show_all(scroll);

            Self {
                button,
                popover,
                zoom_reset,
                scroll,
                stack,
                panel: Cell::new(Panel::Main),
                entries,
                branches: [
                    (tabs, Panel::Tabs),
                    (bookmarks, Panel::Bookmarks),
                    (tools, Panel::Tools),
                ],
                first: [first_main, tab_back, bookmark_back, tools_back],
                bookmarks_bar_label,
                bookmarks_bar_row,
            }
        }
    }

    pub(super) unsafe fn connect(&self, data: *mut c_void) {
        unsafe {
            connect(self.button, c"clicked", open as Handler, data);
            connect(self.popover, c"key-press-event", on_key as Handler, data);
            for (item, handler) in &self.entries {
                connect(*item, c"clicked", *handler, data);
            }
            for (button, _) in self.branches {
                connect(button, c"clicked", open_branch as Handler, data);
            }
            for &button in &self.first[1..] {
                connect(button, c"clicked", go_back as Handler, data);
            }
        }
    }

    unsafe fn set_panel(&self, panel: Panel) {
        let previous = self.panel.replace(panel);
        let focus = if panel == Panel::Main {
            self.branches
                .iter()
                .find(|(_, branch)| *branch == previous)
                .map_or(self.first[0], |(button, _)| *button)
        } else {
            self.first[panel as usize]
        };
        unsafe {
            gtk_stack_set_visible_child_name(self.stack, panel.name().as_ptr());
            gtk_adjustment_set_value(gtk_scrolled_window_get_vadjustment(self.scroll), 0.0);
            gtk_widget_grab_focus(focus);
        }
    }

    pub(super) fn show(&self, window: *mut Widget, bookmarks_bar_visible: bool) {
        unsafe {
            let label = if bookmarks_bar_visible {
                c"ブックマークバーを非表示"
            } else {
                c"ブックマークバーを表示"
            };
            gtk_label_set_text(self.bookmarks_bar_label, label.as_ptr());
            atk_object_set_name(
                gtk_widget_get_accessible(self.bookmarks_bar_row),
                label.as_ptr(),
            );
            let width = (gtk_widget_get_allocated_width(window) - super::dpi::px(44))
                .clamp(super::dpi::px(215), super::dpi::px(312));
            gtk_widget_set_size_request(self.scroll, width, -1);
            let height = (gtk_widget_get_allocated_height(window) - super::dpi::px(100))
                .clamp(super::dpi::px(100), super::dpi::px(580));
            gtk_scrolled_window_set_max_content_height(self.scroll, height);
            self.panel.set(Panel::Main);
            gtk_stack_set_visible_child_name(self.stack, Panel::Main.name().as_ptr());
            gtk_popover_popup(self.popover);
            self.set_panel(Panel::Main);
        }
    }

    pub(super) unsafe fn popdown(&self) {
        unsafe { gtk_popover_popdown(self.popover) }
    }

    pub(super) fn close_if_open(&self) -> bool {
        super::close_visible_panel(self.popover)
    }

    pub(super) fn has_focus(&self, window: *mut Widget) -> bool {
        unsafe {
            let focus = gtk_window_get_focus(window);
            !focus.is_null()
                && (focus == self.popover || gtk_widget_is_ancestor(focus, self.popover) != 0)
        }
    }

    pub(super) fn handle_key(&self, key: u32) -> bool {
        if unsafe { gtk_widget_get_visible(self.popover) } == 0 {
            return false;
        }
        unsafe {
            match key {
                0xff1b | 0xff51 if self.panel.get() != Panel::Main => self.set_panel(Panel::Main),
                0xff1b => {
                    self.popdown();
                    gtk_widget_grab_focus(self.button);
                }
                0xff53 if self.panel.get() == Panel::Main => {
                    let Some((_, panel)) = self
                        .branches
                        .iter()
                        .find(|(button, _)| gtk_widget_has_focus(*button) != 0)
                    else {
                        return false;
                    };
                    self.set_panel(*panel);
                }
                _ => return false,
            }
        }
        true
    }
}

unsafe fn menu_row(
    icon: Icon,
    label: &str,
    shortcut: &str,
    has_submenu: bool,
) -> (*mut Widget, *mut Widget) {
    unsafe {
        let button = gtk_button_new();
        style_class(button, c"hayate-menu-item");
        style_class(button, c"hayate-menu-action");
        let row = gtk_box_new(BOX_HORIZONTAL, 9);
        gtk_box_pack_start(row, icon.image(18), 0, 0, 0);
        let label = ctext(label);
        let text = gtk_label_new(label.as_ptr());
        gtk_label_set_xalign(text, 0.0);
        gtk_box_pack_start(row, text, 1, 1, 0);
        if has_submenu {
            gtk_box_pack_start(row, Icon::ChevronRight.image(16), 0, 0, 0);
        } else if !shortcut.is_empty() {
            let hint = gtk_label_new(ctext(shortcut).as_ptr());
            style_class(hint, c"hayate-menu-shortcut");
            gtk_box_pack_start(row, hint, 0, 0, 0);
        }
        gtk_container_add(button, row);
        atk_object_set_name(gtk_widget_get_accessible(button), label.as_ptr());
        (button, text)
    }
}

unsafe fn branch(parent: *mut Widget, icon: Icon, title: &str) -> *mut Widget {
    unsafe {
        let (row, _) = menu_row(icon, title, "", true);
        gtk_box_pack_start(parent, row, 0, 0, 0);
        row
    }
}

unsafe fn divider(parent: *mut Widget) {
    unsafe {
        let separator = gtk_separator_new(BOX_HORIZONTAL);
        style_class(separator, c"hayate-menu-divider");
        gtk_box_pack_start(parent, separator, 0, 0, 0);
    }
}

unsafe fn subpanel(stack: *mut Widget, panel: Panel, title: &str) -> (*mut Widget, *mut Widget) {
    unsafe {
        let list = gtk_box_new(BOX_VERTICAL, 2);
        let (back, _) = menu_row(Icon::Back, title, "", false);
        style_class(back, c"hayate-menu-back");
        atk_object_set_name(
            gtk_widget_get_accessible(back),
            ctext(&format!("{title}からメインメニューに戻る")).as_ptr(),
        );
        gtk_box_pack_start(list, back, 0, 0, 0);
        divider(list);
        gtk_stack_add_named(stack, list, panel.name().as_ptr());
        (list, back)
    }
}

pub(super) unsafe fn menu_item(label: &str) -> *mut Widget {
    unsafe {
        let button = gtk_button_new();
        let row = gtk_box_new(BOX_HORIZONTAL, 0);
        let text = gtk_label_new(ctext(label).as_ptr());
        gtk_label_set_xalign(text, 0.0);
        gtk_box_pack_start(row, text, 1, 1, 0);
        gtk_container_add(button, row);
        gtk_widget_set_halign(button, 0);
        style_class(button, c"hayate-menu-item");
        button
    }
}

extern "C" fn open(_button: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        state.open_browser_menu();
        0
    });
}

extern "C" fn open_branch(button: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        let menu = &state.menu_widgets;
        if let Some((_, panel)) = menu.branches.iter().find(|(row, _)| *row == button) {
            unsafe { menu.set_panel(*panel) };
        }
        0
    });
}

extern "C" fn go_back(_: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        unsafe { state.menu_widgets.set_panel(Panel::Main) };
        0
    });
}

extern "C" fn on_key(_: *mut Widget, event: *const GdkEvent, data: *mut c_void) -> c_int {
    let mut key = 0;
    if unsafe { gdk_event_get_keyval(event, &mut key) } == 0 {
        return 0;
    }
    callback(data, |state| state.menu_widgets.handle_key(key).into())
}

extern "C" fn menu_new_tab(_item: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        state.dismiss_popovers();
        state.create(String::new());
        0
    });
}

extern "C" fn menu_reopen_tab(_item: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        state.dismiss_popovers();
        state.reopen_tab();
        0
    });
}

extern "C" fn menu_tab_search(_item: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        state.open_tab_search();
        0
    });
}

extern "C" fn menu_library(_item: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        state.dismiss_popovers();
        state.open_library(false);
        0
    });
}

extern "C" fn menu_history(_item: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        state.dismiss_popovers();
        state.open_library(true);
        0
    });
}

extern "C" fn menu_find(_item: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        state.dismiss_popovers();
        state.open_find();
        0
    });
}

extern "C" fn menu_bookmarks_bar(_item: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        state.dismiss_popovers();
        state.toggle_bookmarks_bar();
        0
    });
}

extern "C" fn menu_bookmark_tabs(_item: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        state.dismiss_popovers();
        state.bookmark_tabs();
        0
    });
}

extern "C" fn menu_copy_address(_item: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        state.dismiss_popovers();
        state.copy_page_address();
        0
    });
}

extern "C" fn menu_downloads(_item: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        state.dismiss_popovers();
        state.downloads.show();
        0
    });
}

extern "C" fn menu_software_info(_item: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        state.show_software_info();
        0
    });
}

extern "C" fn menu_settings(_item: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        state.dismiss_popovers();
        state.open_settings();
        0
    });
}

extern "C" fn menu_apps(_item: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        state.dismiss_popovers();
        state.navigate(Action::Address("hayate:apps".into(), None));
        0
    });
}

extern "C" fn menu_task_manager(_item: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        state.open_task_manager();
        0
    });
}

extern "C" fn menu_developer_console(_item: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        state.open_developer_console();
        0
    });
}

extern "C" fn menu_install_app(_item: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        state.dismiss_popovers();
        if let Some(page) = state.current_library_page() {
            let mut manager = url::Url::parse("hayate:apps").unwrap();
            manager.query_pairs_mut().append_pair("install", &page.url);
            state.create(manager.into());
        }
        0
    });
}

extern "C" fn menu_fullscreen(_item: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        state.dismiss_popovers();
        state.toggle_fullscreen();
        0
    });
}

extern "C" fn menu_close_window(_item: *mut Widget, data: *mut c_void) {
    let mut window = std::ptr::null_mut();
    callback(data, |state| {
        state.dismiss_popovers();
        window = state.window;
        0
    });
    if !window.is_null() {
        unsafe { gtk_window_close(window) };
    }
}

extern "C" fn menu_new_window(_: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        state.new_window(false);
        0
    });
}
extern "C" fn menu_private_window(_: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        state.new_window(true);
        0
    });
}

extern "C" fn menu_clear_data(_: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        state.show_clear_data();
        0
    });
}
