use std::{
    cell::Cell,
    collections::HashSet,
    ffi::{c_char, c_int, c_void},
    io::{Read, Write},
    mem::MaybeUninit,
    path::Path,
    ptr,
};

use super::{
    Icon, State, callback, connect, ctext, gtk::*, library::Page, read_c_string, session::Action,
    style_class,
};

const TEXT: c_int = 0;
const URL: c_int = 1;

pub(super) struct LibraryWidgets {
    star: *mut Widget,
    displayed_star: Cell<Option<bool>>,
    menu: *mut Widget,
    default_anchor: *mut Widget,
    pub(super) popover: *mut Widget,
    bookmarks_bar: *mut Widget,
    bookmark_strip: *mut Widget,
    bookmark_buttons: Vec<(*mut Widget, Page)>,
    bookmark_label_width: c_int,
    completion: *mut Widget,
    model: *mut Widget,
    panel: *mut Widget,
    search: *mut Widget,
    groups: *mut Widget,
    bookmark_urls: HashSet<String>,
    actions: Vec<(*mut Widget, RowAction)>,
    rows: Vec<LibraryRow>,
    empty: [*mut Widget; 2],
}

struct LibraryRow {
    widget: *mut Widget,
    text: String,
    url: String,
    group: usize,
}

enum RowAction {
    Navigate(String),
    Remove(String, bool),
    Edit(*mut Widget, *mut Widget),
    Save(String, *mut Widget),
    ClearHistory(bool),
    TransferBookmarks { export: bool },
}

impl LibraryWidgets {
    pub(super) unsafe fn new(
        entry: *mut Widget,
        omnibox: *mut Widget,
        anchor: *mut Widget,
    ) -> Self {
        unsafe {
            let star = Icon::Bookmark.button(c"ブックマークに追加 (Ctrl+D)");
            gtk_widget_set_sensitive(star, 0);
            gtk_widget_set_name(star, c"hayate-address-bookmark".as_ptr());
            style_class(star, c"hayate-tool-button");
            gtk_widget_set_halign(star, ALIGN_END);
            gtk_widget_set_valign(star, ALIGN_CENTER);
            gtk_widget_set_margin_end(star, 4);
            gtk_overlay_add_overlay(omnibox, star);

            let bookmarks_bar = gtk_box_new(BOX_HORIZONTAL, 4);
            gtk_widget_set_name(bookmarks_bar, c"hayate-bookmarks-bar".as_ptr());
            gtk_widget_set_no_show_all(bookmarks_bar, 1);
            let scroll = gtk_scrolled_window_new(ptr::null_mut(), ptr::null_mut());
            gtk_scrolled_window_set_policy(scroll, POLICY_AUTOMATIC, POLICY_NEVER);
            let bookmark_strip = gtk_box_new(BOX_HORIZONTAL, 4);
            gtk_container_add(scroll, bookmark_strip);
            gtk_box_pack_start(bookmarks_bar, scroll, 1, 1, 0);
            let menu = Icon::Bookmarks.button(c"ブックマークと履歴 (Ctrl+Shift+O)");
            style_class(menu, c"hayate-tool-button");
            gtk_box_pack_start(bookmarks_bar, menu, 0, 0, 0);
            gtk_widget_show_all(scroll);
            gtk_widget_show_all(menu);

            let popover = gtk_popover_new(anchor);
            gtk_popover_set_modal(popover, 0);
            const POS_BOTTOM: c_int = 3;
            gtk_popover_set_position(popover, POS_BOTTOM);
            gtk_widget_set_name(popover, c"hayate-library".as_ptr());

            let string = g_type_from_name(c"gchararray".as_ptr());
            let columns = [string, string];
            let model = gtk_list_store_newv(columns.len() as c_int, columns.as_ptr());
            let completion = gtk_entry_completion_new();
            gtk_entry_completion_set_model(completion, model);
            gtk_entry_completion_set_minimum_key_length(completion, 1);
            gtk_entry_completion_set_text_column(completion, TEXT);
            gtk_entry_completion_set_match_func(completion, history_matches, ptr::null_mut(), None);
            gtk_entry_set_completion(entry, completion);
            g_object_unref(completion.cast());
            g_object_unref(model.cast());

            Self {
                star,
                displayed_star: Cell::new(None),
                menu,
                default_anchor: anchor,
                popover,
                bookmarks_bar,
                bookmark_strip,
                bookmark_buttons: Vec::new(),
                bookmark_label_width: 24,
                completion,
                model,
                panel: ptr::null_mut(),
                search: ptr::null_mut(),
                groups: ptr::null_mut(),
                bookmark_urls: HashSet::new(),
                actions: Vec::new(),
                rows: Vec::new(),
                empty: [ptr::null_mut(); 2],
            }
        }
    }

    pub(super) fn bar(&self) -> *mut Widget {
        self.bookmarks_bar
    }

    pub(super) fn bar_visible(&self) -> bool {
        unsafe { gtk_widget_get_visible(self.bookmarks_bar) != 0 }
    }

    pub(super) fn set_bar_visible(&self, visible: bool) {
        if self.bar_visible() == visible {
            return;
        }
        unsafe {
            if !visible {
                gtk_popover_set_relative_to(self.popover, self.default_anchor);
            }
            gtk_widget_set_visible(self.bookmarks_bar, visible.into());
            if visible {
                gtk_popover_set_relative_to(self.popover, self.menu);
            }
        }
    }

    pub(super) fn set_bar_appearance(&mut self, compact: bool, width: u16) {
        self.bookmark_label_width = c_int::from(width);
        unsafe {
            let context = gtk_widget_get_style_context(self.bookmarks_bar);
            if compact {
                gtk_style_context_add_class(context, c"compact".as_ptr());
            } else {
                gtk_style_context_remove_class(context, c"compact".as_ptr());
            }
            for (button, _) in &self.bookmark_buttons {
                gtk_label_set_max_width_chars(
                    gtk_bin_get_child(*button),
                    self.bookmark_label_width,
                );
            }
        }
    }

    fn refresh_bar(&mut self, bookmarks: &[Page], data: *mut c_void) {
        if self
            .bookmark_buttons
            .iter()
            .rev()
            .map(|(_, page)| page)
            .eq(bookmarks)
        {
            return;
        }
        unsafe {
            for (button, _) in self.bookmark_buttons.drain(..) {
                gtk_widget_destroy(button);
            }
            for page in bookmarks.iter().rev() {
                let button = gtk_button_new();
                let title = ctext(&page.title);
                let label = gtk_label_new(title.as_ptr());
                gtk_label_set_ellipsize(label, 3);
                gtk_label_set_max_width_chars(label, self.bookmark_label_width);
                style_class(button, c"hayate-bookmark-item");
                gtk_widget_set_tooltip_text(
                    button,
                    ctext(&format!("{}\n{}", page.title, page.url)).as_ptr(),
                );
                gtk_container_add(button, label);
                gtk_box_pack_start(self.bookmark_strip, button, 0, 0, 0);
                connect(button, c"clicked", activate_bookmark as *const c_void, data);
                super::drag_ui::connect_bookmark(button, data);
                gtk_widget_show_all(button);
                self.bookmark_buttons.push((button, page.clone()));
            }
        }
    }

    pub(super) unsafe fn connect(&self, data: *mut c_void) {
        unsafe {
            super::drag_ui::connect_bar(self.bookmarks_bar, data);
            connect(self.menu, c"clicked", show_library as *const c_void, data);
            connect(
                self.star,
                c"clicked",
                toggle_bookmark as *const c_void,
                data,
            );
            connect(
                self.completion,
                c"match-selected",
                select_suggestion as *const c_void,
                data,
            );
        }
    }

    pub(super) unsafe fn popdown(&self) {
        unsafe { gtk_popover_popdown(self.popover) }
    }

    pub(super) fn close_if_open(&self) -> bool {
        super::close_visible_panel(self.popover)
    }

    pub(super) fn refresh(&mut self, history: &[Page], bookmarks: &[Page], data: *mut c_void) {
        self.bookmark_urls = bookmarks.iter().map(|page| page.url.clone()).collect();
        self.refresh_bar(bookmarks, data);
        let mut seen = HashSet::new();
        unsafe {
            gtk_list_store_clear(self.model);
            for page in bookmarks
                .iter()
                .chain(history)
                .filter(|page| seen.insert(page.url.as_str()))
                .take(600)
            {
                let text = ctext(&format!("{}  ·  {}", page.title, page.url));
                let url = ctext(&page.url);
                let mut iter = MaybeUninit::<TreeIter>::uninit();
                gtk_list_store_append(self.model, iter.as_mut_ptr());
                gtk_list_store_set(
                    self.model,
                    iter.as_mut_ptr(),
                    TEXT,
                    text.as_ptr(),
                    URL,
                    url.as_ptr(),
                    -1i32,
                );
            }
        }
    }

    pub(super) fn update_star(&self, page: Option<&Page>) {
        let saved = page.map(|page| self.bookmark_urls.contains(&page.url));
        if self.displayed_star.replace(saved) == saved {
            return;
        }
        let (symbol, tooltip) = if saved == Some(true) {
            (Icon::BookmarkFilled, c"ブックマークを解除 (Ctrl+D)")
        } else {
            (Icon::Bookmark, c"ブックマークに追加 (Ctrl+D)")
        };
        unsafe {
            gtk_widget_set_sensitive(self.star, page.is_some().into());
            let context = gtk_widget_get_style_context(self.star);
            if saved == Some(true) {
                gtk_style_context_add_class(context, c"saved".as_ptr());
            } else {
                gtk_style_context_remove_class(context, c"saved".as_ptr());
            }
            symbol.set_button(self.star, tooltip);
        }
    }

    pub(super) fn bookmark_url(&self, button: *mut Widget) -> Option<&str> {
        self.bookmark_buttons
            .iter()
            .find(|(item, _)| *item == button)
            .map(|(_, page)| page.url.as_str())
    }

    unsafe fn show(
        &mut self,
        history: &[Page],
        bookmarks: &[Page],
        history_selected: bool,
        query: &str,
        data: *mut c_void,
    ) {
        unsafe {
            if !self.panel.is_null() {
                gtk_widget_destroy(self.panel);
            }
            self.actions.clear();
            self.rows.clear();
            self.empty = [ptr::null_mut(); 2];
            let panel = gtk_box_new(BOX_VERTICAL, 6);
            let search = gtk_entry_new();
            gtk_entry_set_placeholder_text(search, c"履歴とブックマークを検索".as_ptr());
            gtk_entry_set_text(search, ctext(query).as_ptr());
            gtk_box_pack_start(panel, search, 0, 0, 0);
            let stack = gtk_notebook_new();
            gtk_widget_set_size_request(stack, 410, -1);
            for (is_history, entries, title, empty) in [
                (
                    false,
                    bookmarks,
                    c"ブックマーク",
                    c"ブックマークはありません",
                ),
                (true, history, c"履歴", c"履歴はありません"),
            ] {
                let pane = gtk_box_new(BOX_VERTICAL, 4);
                let scroll = gtk_scrolled_window_new(ptr::null_mut(), ptr::null_mut());
                gtk_scrolled_window_set_policy(scroll, POLICY_NEVER, POLICY_AUTOMATIC);
                gtk_scrolled_window_set_min_content_height(scroll, 242);
                let list = gtk_box_new(BOX_VERTICAL, 2);
                gtk_container_add(scroll, list);
                gtk_box_pack_start(pane, scroll, 1, 1, 0);
                if entries.is_empty() {
                    let message = gtk_label_new(empty.as_ptr());
                    style_class(message, c"hayate-library-empty");
                    gtk_box_pack_start(list, message, 0, 0, 0);
                } else {
                    let message = gtk_label_new(c"一致する項目はありません。".as_ptr());
                    style_class(message, c"hayate-library-empty");
                    self.empty[usize::from(is_history)] = message;
                    gtk_box_pack_start(list, message, 0, 0, 0);
                }
                for page in entries {
                    let item = gtk_box_new(BOX_VERTICAL, 2);
                    let row = gtk_box_new(BOX_HORIZONTAL, 3);
                    gtk_box_pack_start(item, row, 0, 0, 0);
                    let open = gtk_button_new();
                    style_class(open, c"hayate-library-row");
                    let text = gtk_label_new(ctext(&page.title).as_ptr());
                    gtk_label_set_xalign(text, 0.0);
                    gtk_label_set_max_width_chars(text, 34);
                    gtk_label_set_ellipsize(text, 3);
                    gtk_container_add(open, text);
                    gtk_widget_set_tooltip_text(open, ctext(&page.url).as_ptr());
                    gtk_box_pack_start(row, open, 1, 1, 0);
                    self.add_action(open, RowAction::Navigate(page.url.clone()), data);
                    if !is_history {
                        let edit = gtk_button_new_with_label(c"名前を編集".as_ptr());
                        gtk_box_pack_start(row, edit, 0, 0, 0);
                        let editor = gtk_box_new(BOX_HORIZONTAL, 3);
                        let input = gtk_entry_new();
                        gtk_entry_set_placeholder_text(input, c"ブックマーク名".as_ptr());
                        gtk_entry_set_max_length(input, 256);
                        gtk_entry_set_text(input, ctext(&page.title).as_ptr());
                        let save = gtk_button_new_with_label(c"保存".as_ptr());
                        gtk_box_pack_start(editor, input, 1, 1, 0);
                        gtk_box_pack_start(editor, save, 0, 0, 0);
                        gtk_widget_show_all(editor);
                        gtk_widget_set_no_show_all(editor, 1);
                        gtk_widget_set_visible(editor, 0);
                        self.add_action(edit, RowAction::Edit(editor, input), data);
                        self.add_action(save, RowAction::Save(page.url.clone(), input), data);
                        gtk_box_pack_start(item, editor, 0, 0, 0);
                    }
                    let tooltip = if is_history {
                        c"この履歴を削除"
                    } else {
                        c"ブックマークを解除"
                    };
                    let remove = Icon::Delete.button(tooltip);
                    style_class(remove, c"hayate-tab-close");
                    gtk_box_pack_start(row, remove, 0, 0, 0);
                    self.add_action(
                        remove,
                        RowAction::Remove(page.url.clone(), is_history),
                        data,
                    );
                    gtk_box_pack_start(list, item, 0, 0, 0);
                    self.rows.push(LibraryRow {
                        widget: item,
                        text: format!("{}\n{}", page.title, page.url).to_lowercase(),
                        url: page.url.clone(),
                        group: usize::from(is_history),
                    });
                }
                if is_history && !entries.is_empty() {
                    let clear = gtk_button_new_with_label(c"閲覧履歴を消去…".as_ptr());
                    gtk_box_pack_start(pane, clear, 0, 0, 0);
                    self.add_action(clear, RowAction::ClearHistory(false), data);
                }
                if !is_history && !super::is_private() {
                    let transfer = gtk_box_new(BOX_HORIZONTAL, 4);
                    for (export, label) in
                        [(false, c"HTML から取り込む…"), (true, c"HTML に書き出す…")]
                    {
                        let button = gtk_button_new_with_label(label.as_ptr());
                        gtk_box_pack_start(transfer, button, 1, 1, 0);
                        self.add_action(button, RowAction::TransferBookmarks { export }, data);
                    }
                    gtk_box_pack_start(pane, transfer, 0, 0, 0);
                }
                gtk_notebook_append_page(stack, pane, gtk_label_new(title.as_ptr()));
            }
            self.panel = panel;
            self.search = search;
            self.groups = stack;
            gtk_box_pack_start(panel, stack, 1, 1, 0);
            gtk_container_add(self.popover, panel);
            gtk_widget_show_all(panel);
            self.filter(query);
            connect(search, c"changed", filter_library as *const c_void, data);
            connect(
                search,
                c"activate",
                open_first_result as *const c_void,
                data,
            );
            gtk_notebook_set_current_page(stack, history_selected.into());
            gtk_popover_popup(self.popover);
            gtk_widget_grab_focus(search);
        }
    }

    fn filter(&self, query: &str) {
        let query = query.to_lowercase();
        let mut found = [false; 2];
        for row in &self.rows {
            let visible = query.split_whitespace().all(|term| row.text.contains(term));
            found[row.group] |= visible;
            unsafe { gtk_widget_set_visible(row.widget, visible.into()) };
        }
        for (message, found) in self.empty.into_iter().zip(found) {
            if !message.is_null() {
                unsafe { gtk_widget_set_visible(message, (!found).into()) };
            }
        }
    }

    unsafe fn add_action(&mut self, button: *mut Widget, action: RowAction, data: *mut c_void) {
        self.actions.push((button, action));
        unsafe {
            connect(
                button,
                c"clicked",
                activate_library_row as *const c_void,
                data,
            )
        };
    }
}

impl State {
    pub(super) fn current_library_page(&self) -> Option<Page> {
        let tab = &self.tabs[self.current()?];
        // The worker publishes a pending address before it has committed a document.
        if tab.cancel.is_some() || tab.committed != tab.address {
            return None;
        }
        Page::new(&tab.address, &tab.title)
    }

    pub(super) fn library_refresh(&mut self) {
        match (self.library.entries(false), self.library.entries(true)) {
            (Ok(history), Ok(bookmarks)) => {
                self.library_widgets
                    .refresh(&history, &bookmarks, self.callbacks)
            }
            (Err(error), _) | (_, Err(error)) => eprintln!("閲覧データを読み取れません: {error}"),
        }
    }

    pub(super) fn toggle_bookmark(&mut self) {
        if let Some(page) = self.current_library_page() {
            match self.library.toggle_bookmark(&page) {
                Ok(_) => self.library_refresh(),
                Err(error) => self.library_error(&error),
            }
            self.update_chrome();
        }
    }

    pub(super) fn bookmark_tabs(&mut self) {
        let pages: Vec<_> = self
            .tabs
            .iter()
            .filter(|tab| tab.cancel.is_none() && tab.committed == tab.address)
            .filter_map(|tab| Page::new(&tab.address, &tab.title))
            .collect();
        match self.library.bookmark_pages(&pages) {
            Ok(()) => self.library_refresh(),
            Err(error) => self.library_error(&error),
        }
        self.update_chrome();
    }

    fn transfer_bookmarks(&mut self, export: bool, query: &str) {
        if super::is_private() {
            return;
        }
        self.dismiss_popovers();
        let title = if export {
            c"ブックマークを書き出す"
        } else {
            c"ブックマークを取り込む"
        };
        let path = unsafe {
            let chooser = gtk_file_chooser_native_new(
                title.as_ptr(),
                self.window,
                i32::from(export),
                if export {
                    c"書き出す"
                } else {
                    c"取り込む"
                }
                .as_ptr(),
                c"キャンセル".as_ptr(),
            );
            if export {
                gtk_file_chooser_set_current_name(chooser, c"bookmarks.html".as_ptr());
                gtk_file_chooser_set_do_overwrite_confirmation(chooser, 1);
            }
            let path = (gtk_native_dialog_run(chooser) == -3)
                .then(|| super::download_ui::selected_path(chooser))
                .flatten();
            g_object_unref(chooser.cast());
            path
        };
        let Some(path) = path else { return };
        let result = if export {
            self.library
                .entries(true)
                .map_err(std::io::Error::other)
                .and_then(|pages| export_bookmarks(&path, &pages))
        } else {
            import_bookmarks(&path).and_then(|pages| {
                self.library
                    .bookmark_pages(&pages)
                    .map_err(std::io::Error::other)
            })
        };
        match result {
            Ok(()) => self.show_library(false, query),
            Err(error) => self.library_error(&error),
        }
    }

    pub(super) fn open_library(&mut self, history_selected: bool) {
        self.show_library(history_selected, "");
    }

    pub(super) fn show_library(&mut self, history_selected: bool, query: &str) {
        match (self.library.entries(false), self.library.entries(true)) {
            (Ok(history), Ok(bookmarks)) => unsafe {
                self.library_widgets
                    .refresh(&history, &bookmarks, self.callbacks);
                self.library_widgets.show(
                    &history,
                    &bookmarks,
                    history_selected,
                    query,
                    self.callbacks,
                );
            },
            (Err(error), _) | (_, Err(error)) => self.library_error(&error),
        }
    }

    fn library_error(&mut self, error: &impl std::fmt::Display) {
        eprintln!("Hayate: {error}");
        if let Some(index) = self.current() {
            self.tabs[index].status = "閲覧データを更新できませんでした。".into();
        }
        self.update_chrome();
    }
}

extern "C" fn filter_library(entry: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        let query = unsafe { read_c_string(gtk_entry_get_text(entry)) };
        state.library_widgets.filter(&query);
        0
    });
}

extern "C" fn open_first_result(entry: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        let query = unsafe { read_c_string(gtk_entry_get_text(entry)) };
        if query.trim().is_empty() {
            return 0;
        }
        let library = &state.library_widgets;
        let group = unsafe { gtk_notebook_get_current_page(library.groups) } as usize;
        if let Some(row) = library
            .rows
            .iter()
            .find(|row| row.group == group && unsafe { gtk_widget_get_visible(row.widget) != 0 })
        {
            let url = row.url.clone();
            state.dismiss_popovers();
            state.navigate(Action::Address(url, None));
        }
        0
    });
}

fn import_bookmarks(path: &Path) -> std::io::Result<Vec<Page>> {
    const MAX_BYTES: u64 = 8 * 1024 * 1024;
    const MAX_ENTRIES: usize = 10_000;
    let metadata = path.metadata()?;
    if !metadata.is_file() || metadata.len() > MAX_BYTES {
        return Err(std::io::Error::other(
            "8 MiB 以下の HTML ファイルを選んでください。",
        ));
    }
    let mut input = String::new();
    std::fs::File::open(path)?
        .take(MAX_BYTES + 1)
        .read_to_string(&mut input)?;
    if input.len() as u64 > MAX_BYTES {
        return Err(std::io::Error::other(
            "HTML ファイルが 8 MiB を超えています。",
        ));
    }
    let document = crate::html::parse(&input);
    let mut seen = HashSet::new();
    let pages: Vec<_> = document
        .walk(crate::html::Document::ROOT)
        .filter(|(_, node)| node.name() == Some("a"))
        .filter_map(|(id, node)| Page::new(node.attribute("href")?, &document.text_content(id)))
        .filter(|page| seen.insert(page.url.clone()))
        .take(MAX_ENTRIES + 1)
        .collect();
    if pages.is_empty() || pages.len() > MAX_ENTRIES {
        return Err(std::io::Error::other(
            "1～10,000 件の HTTP(S) ブックマークが必要です。",
        ));
    }
    Ok(pages)
}

fn export_bookmarks(path: &Path, pages: &[Page]) -> std::io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| std::io::Error::other("保存先がありません。"))?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    writeln!(
        file,
        "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<meta charset=\"utf-8\">\n<title>Bookmarks</title>\n<h1>Bookmarks</h1>\n<dl><p>"
    )?;
    for page in pages.iter().rev() {
        writeln!(
            file,
            "<dt><a href=\"{}\">{}</a>",
            crate::browser::escape_markup(&page.url),
            crate::browser::escape_markup(&page.title)
        )?;
    }
    writeln!(file, "</dl><p>")?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|error| error.error)?;
    Ok(())
}

unsafe fn column(model: *mut Widget, iter: *const TreeIter, index: c_int) -> String {
    let mut text = ptr::null_mut::<c_char>();
    unsafe {
        gtk_tree_model_get(model, iter, index, &mut text as *mut *mut c_char, -1i32);
        let value = read_c_string(text);
        g_free(text.cast());
        value
    }
}

extern "C" fn history_matches(
    completion: *mut Widget,
    key: *const c_char,
    iter: *const TreeIter,
    _data: *mut c_void,
) -> c_int {
    let (key, text) = unsafe {
        let model = gtk_entry_completion_get_model(completion);
        (read_c_string(key), column(model, iter, TEXT))
    };
    text.to_lowercase().contains(&key).into()
}

extern "C" fn select_suggestion(
    _completion: *mut Widget,
    model: *mut Widget,
    iter: *const TreeIter,
    data: *mut c_void,
) -> c_int {
    callback(data, |state| {
        let url = unsafe { column(model, iter, URL) };
        if url.is_empty() {
            return 0;
        }
        state.navigate(Action::Address(url, None));
        1
    })
}

extern "C" fn show_library(_button: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        if !state.library_widgets.close_if_open() {
            state.dismiss_popovers();
            state.open_library(false);
        }
        0
    });
}

extern "C" fn activate_bookmark(button: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        if let Some((_, page)) = state
            .library_widgets
            .bookmark_buttons
            .iter()
            .find(|(widget, _)| *widget == button)
        {
            state.navigate(Action::Address(page.url.clone(), None));
        }
        0
    });
}

extern "C" fn toggle_bookmark(_button: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        state.toggle_bookmark();
        0
    });
}

extern "C" fn activate_library_row(button: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        let Some((_, action)) = state
            .library_widgets
            .actions
            .iter_mut()
            .find(|(widget, _)| *widget == button)
        else {
            return 0;
        };
        let query = unsafe { read_c_string(gtk_entry_get_text(state.library_widgets.search)) };
        match action {
            RowAction::Navigate(url) => {
                let url = url.clone();
                unsafe { gtk_popover_popdown(state.library_widgets.popover) };
                state.navigate(Action::Address(url, None));
            }
            RowAction::Remove(url, history) => {
                let history = *history;
                let result = if history {
                    state.library.remove_history(url)
                } else {
                    state.library.remove_bookmark(url)
                };
                match result {
                    Ok(()) => state.show_library(history, &query),
                    Err(error) => state.library_error(&error),
                }
            }
            RowAction::Edit(editor, input) => unsafe {
                gtk_widget_set_visible(*editor, 1);
                gtk_widget_grab_focus(*input);
            },
            RowAction::Save(url, input) => {
                let title = unsafe { read_c_string(gtk_entry_get_text(*input)) };
                if let Some(page) = Page::new(url, &title) {
                    match state.library.rename_bookmark(&page) {
                        Ok(()) => state.show_library(false, &query),
                        Err(error) => state.library_error(&error),
                    }
                }
            }
            RowAction::TransferBookmarks { export } => {
                let export = *export;
                state.transfer_bookmarks(export, &query);
            }
            RowAction::ClearHistory(armed) if !*armed => {
                *armed = true;
                unsafe {
                    gtk_button_set_label(button, c"すべての閲覧履歴を消去する".as_ptr())
                };
            }
            RowAction::ClearHistory(_) => match state.library.clear_history() {
                Ok(()) => state.open_library(true),
                Err(error) => state.library_error(&error),
            },
        }
        0
    });
}
