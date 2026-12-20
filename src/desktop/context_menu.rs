use std::{ffi::c_void, ptr};

use crate::layout::TextAlignment;

use super::{
    State, Tab, callback, connect,
    gtk::*,
    menu_ui::menu_item,
    session::{Action, Command, ContextMenu, ImageContext, NewTab},
};

pub(super) struct Popup {
    pub widget: *mut Widget,
    tab: u64,
    version: u64,
    link: Option<NewTab>,
    image: Option<ImageContext>,
    editable: bool,
}

type Handler = extern "C" fn(*mut Widget, *mut c_void);

impl State {
    pub(super) fn show_context_menu(&mut self, tab_id: u64, context: ContextMenu) {
        self.dismiss_context_menus();
        let Some(tab) = self.tabs.iter().find(|tab| tab.id == tab_id) else {
            return;
        };
        let canvas = tab.canvas;
        let version = tab.version;
        let editable = context.editable && tab.editor.is_some();
        type Item = (&'static str, Handler, bool);
        let mut groups: Vec<Vec<Item>> = Vec::new();
        if context.link.is_some() {
            groups.push(vec![
                (
                    crate::ui!("リンクを新しいタブで開く", "Open link in new tab"),
                    open_link,
                    self.modules.tabs,
                ),
                (
                    crate::ui!("リンクのアドレスをコピー", "Copy link address"),
                    copy_link,
                    true,
                ),
            ]);
        }
        if let Some(image) = &context.image {
            let mut items: Vec<Item> = Vec::new();
            if let Some(address) = &image.address {
                if matches!(address.scheme(), "http" | "https") {
                    items.push((
                        crate::ui!("画像を新しいタブで開く", "Open image in new tab"),
                        open_image,
                        self.modules.tabs,
                    ));
                }
                items.push((
                    crate::ui!("画像のアドレスをコピー", "Copy image address"),
                    copy_image_address,
                    true,
                ));
            }
            items.push((
                crate::ui!("画像をコピー", "Copy image"),
                copy_context_image,
                true,
            ));
            items.push((
                crate::ui!("画像をPNGで保存…", "Save image as PNG…"),
                save_context_image,
                self.modules.save_page,
            ));
            groups.push(items);
        }
        if editable {
            groups.push(vec![
                (crate::ui!("切り取り", "Cut"), cut, true),
                (crate::ui!("コピー", "Copy"), copy, true),
                (crate::ui!("貼り付け", "Paste"), paste, true),
                (crate::ui!("すべて選択", "Select all"), select_all, true),
            ]);
            groups.push(
                alignment_actions()
                    .map(|(label, handler)| (label, handler, true))
                    .into(),
            );
        } else if context.selection && !tab.selection.text.is_empty() {
            groups.push(vec![
                (
                    crate::ui!("選択したテキストをコピー", "Copy selected text"),
                    copy,
                    true,
                ),
                (
                    crate::ui!("選択したテキストを検索", "Search selected text"),
                    search_selected,
                    self.modules.search,
                ),
            ]);
        }
        if groups.is_empty() {
            groups.push(vec![
                (
                    crate::ui!("戻る", "Back"),
                    page_back,
                    self.modules.navigation && tab.back,
                ),
                (
                    crate::ui!("進む", "Forward"),
                    page_forward,
                    self.modules.navigation && tab.forward,
                ),
                (
                    crate::ui!("再読み込み", "Reload"),
                    page_reload,
                    self.modules.reload,
                ),
                (crate::ui!("すべて選択", "Select all"), select_all, true),
            ]);
        }
        unsafe {
            let widget = gtk_popover_new(canvas);
            gtk_widget_set_name(widget, c"hayate-menu".as_ptr());
            gtk_popover_set_pointing_to(
                widget,
                &GdkRectangle {
                    x: context.point.0,
                    y: context.point.1,
                    width: 1,
                    height: 1,
                },
            );
            let rows = gtk_box_new(BOX_VERTICAL, 2);
            gtk_widget_set_size_request(rows, crate::desktop::dpi::px(218), -1);
            gtk_container_add(widget, rows);
            for (index, group) in groups.into_iter().enumerate() {
                if index != 0 {
                    let separator = gtk_separator_new(BOX_HORIZONTAL);
                    super::style_class(separator, c"hayate-menu-divider");
                    gtk_box_pack_start(rows, separator, 0, 0, 0);
                }
                for (label, handler, enabled) in group {
                    let item = menu_item(label);
                    gtk_widget_set_sensitive(item, enabled.into());
                    gtk_box_pack_start(rows, item, 0, 0, 0);
                    connect(item, c"clicked", handler as *const c_void, self.callbacks);
                }
            }
            self.context_popup = Some(Popup {
                widget,
                tab: tab_id,
                version,
                link: context.link,
                image: context.image,
                editable,
            });
            gtk_widget_show_all(rows);
            gtk_popover_popup(widget);
        }
    }

    fn take_context(&mut self) -> Option<Popup> {
        let popup = self.context_popup.take()?;
        unsafe { gtk_widget_destroy(popup.widget) };
        self.tabs
            .iter()
            .any(|tab| tab.id == popup.tab && tab.version == popup.version)
            .then_some(popup)
    }
}

enum Edit {
    Cut,
    Copy,
    Paste,
    SelectAll,
}

impl Tab {
    fn clipboard_action(&self, action: Edit, editable: bool) {
        if editable && self.text_field().is_some() {
            self.edit_shortcut(match action {
                Edit::Cut => "x",
                Edit::Copy => "c",
                Edit::Paste => "v",
                Edit::SelectAll => "a",
            });
        } else {
            match action {
                Edit::Copy => {
                    let _ = self.commands.send(Command::CopySelection(self.version));
                }
                Edit::SelectAll => {
                    let _ = self.commands.send(Command::SelectAll(self.version));
                }
                _ => {}
            }
        }
    }
}

pub(super) unsafe fn clipboard(widget: *mut Widget) -> *mut Widget {
    unsafe {
        gtk_clipboard_get_for_display(
            gtk_widget_get_display(widget),
            gdk_atom_intern_static_string(c"CLIPBOARD".as_ptr()),
        )
    }
}

pub(super) fn copy_text(widget: *mut Widget, text: &str) {
    if text.is_empty() {
        return;
    }
    unsafe {
        let clipboard = clipboard(widget);
        gtk_clipboard_set_text(
            clipboard,
            text.as_ptr().cast(),
            text.len() as std::ffi::c_int,
        );
        gtk_clipboard_store(clipboard);
    }
}

pub(super) fn copy_image(widget: *mut Widget, png: &[u8]) {
    unsafe {
        let stream = g_memory_input_stream_new_from_data(png.as_ptr(), png.len() as isize, None);
        let pixels = gdk_pixbuf_new_from_stream(stream, ptr::null_mut(), ptr::null_mut());
        g_object_unref(stream);
        if !pixels.is_null() {
            let clipboard = clipboard(widget);
            gtk_clipboard_set_image(clipboard, pixels);
            gtk_clipboard_store(clipboard);
            g_object_unref(pixels);
        }
    }
}

extern "C" fn open_image(_: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        if let Some(image) = state.take_context().and_then(|popup| popup.image)
            && let Some(url) = image
                .address
                .filter(|url| matches!(url.scheme(), "http" | "https"))
        {
            state.add_tab(
                Action::Link(url, image.source),
                state.default_zoom,
                None,
                true,
            );
        }
        0
    });
}

extern "C" fn copy_image_address(_: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        if let Some(popup) = state.take_context()
            && let Some(address) = popup.image.and_then(|image| image.address)
            && let Some(tab) = state.tabs.iter().find(|tab| tab.id == popup.tab)
        {
            copy_text(tab.canvas, address.as_str());
        }
        0
    });
}

fn send_image_action(data: *mut c_void, save: bool) {
    callback(data, |state| {
        if let Some(popup) = state.take_context()
            && let Some(image) = popup.image
            && let Some(tab) = state.tabs.iter().find(|tab| tab.id == popup.tab)
        {
            let _ = tab.commands.send(Command::ImageAction {
                node: image.node,
                version: tab.version,
                save,
            });
        }
        0
    });
}

extern "C" fn copy_context_image(_: *mut Widget, data: *mut c_void) {
    send_image_action(data, false);
}

extern "C" fn save_context_image(_: *mut Widget, data: *mut c_void) {
    send_image_action(data, true);
}

extern "C" fn search_selected(_: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        if let Some(popup) = state.take_context()
            && let Some(tab) = state.tabs.iter().find(|tab| tab.id == popup.tab)
            && !tab.selection.text.trim().is_empty()
        {
            let query: String = tab.selection.text.trim().chars().take(2048).collect();
            state.create(format!("?{query}"));
        }
        0
    });
}

macro_rules! page_action {
    ($name:ident, $action:expr) => {
        extern "C" fn $name(_: *mut Widget, data: *mut c_void) {
            callback(data, |state| {
                if state.take_context().is_some() {
                    state.navigate($action);
                }
                0
            });
        }
    };
}

page_action!(page_back, Action::Back);
page_action!(page_forward, Action::Forward);
page_action!(page_reload, Action::Reload);

extern "C" fn open_link(_button: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        if let Some(link) = state.take_context().and_then(|popup| popup.link) {
            state.add_tab(
                Action::Link(link.url, link.source),
                state.default_zoom,
                None,
                false,
            );
        }
        0
    });
}

extern "C" fn copy_link(_button: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        if let Some(popup) = state.take_context()
            && let Some(link) = popup.link
            && let Some(tab) = state.tabs.iter().find(|tab| tab.id == popup.tab)
        {
            copy_text(tab.canvas, link.url.as_str());
        }
        0
    });
}

macro_rules! edit_action {
    ($handler:ident, $command:expr) => {
        extern "C" fn $handler(_button: *mut Widget, data: *mut c_void) {
            callback(data, |state| {
                if let Some(popup) = state.take_context()
                    && let Some(tab) = state.tabs.iter().find(|tab| tab.id == popup.tab)
                {
                    tab.clipboard_action($command, popup.editable);
                }
                0
            });
        }
    };
}

edit_action!(cut, Edit::Cut);
edit_action!(copy, Edit::Copy);
edit_action!(paste, Edit::Paste);
edit_action!(select_all, Edit::SelectAll);

fn alignment_actions() -> [(&'static str, Handler); 3] {
    [
        (crate::ui!("左揃え", "Align left"), align_left),
        (crate::ui!("中央揃え", "Center"), align_center),
        (crate::ui!("右揃え", "Align right"), align_right),
    ]
}

macro_rules! align_action {
    ($handler:ident, $alignment:expr) => {
        extern "C" fn $handler(_button: *mut Widget, data: *mut c_void) {
            callback(data, |state| {
                let tab = if state.context_popup.is_some() {
                    state
                        .take_context()
                        .and_then(|popup| state.tabs.iter().find(|tab| tab.id == popup.tab))
                } else {
                    state.current().map(|index| &state.tabs[index])
                };
                if let Some(tab) = tab
                    && let Some(editor) = &tab.editor
                {
                    let _ = tab.commands.send(Command::AlignEditor {
                        id: editor.id,
                        alignment: $alignment,
                    });
                }
                0
            });
        }
    };
}

align_action!(align_left, TextAlignment::Left);
align_action!(align_center, TextAlignment::Center);
align_action!(align_right, TextAlignment::Right);
