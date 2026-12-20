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
    Icon, State, callback, connect, ctext,
    gtk::*,
    library::{Library, Page, RemovedBookmark},
    read_c_string,
    session::Action,
    style_class,
};

const TEXT: c_int = 0;
const URL: c_int = 1;
const CATEGORY: c_int = 2;

pub(super) struct LibraryWidgets {
    modules: crate::browser::settings::Modules,
    suggestions: bool,
    bar_compact: bool,
    star: *mut Widget,
    displayed_star: Cell<Option<bool>>,
    menu: *mut Widget,
    default_anchor: *mut Widget,
    pub(super) popover: *mut Widget,
    bookmarks_bar: *mut Widget,
    bookmark_strip: *mut Widget,
    bookmark_buttons: Vec<(*mut Widget, Page)>,
    bookmark_label_width: c_int,
    entry: *mut Widget,
    candidates: Vec<Page>,
    engine: crate::browser::settings::SearchEngine,
    completion: *mut Widget,
    model: *mut Widget,
    panel: *mut Widget,
    manager: *mut Widget,
    manager_content: *mut Widget,
    removed_bookmark: Option<RemovedBookmark>,
    search: *mut Widget,
    groups: *mut Widget,
    bookmark_urls: HashSet<String>,
    actions: Vec<(*mut Widget, RowAction)>,
    rows: Vec<LibraryRow>,
    panes: Vec<LibraryPane>,
}

const PAGE_SIZE: usize = 50;

struct LibraryPane {
    entries: Vec<(Page, String)>,
    matches: Vec<usize>,
    offset: usize,
    scroll: *mut Widget,
    empty: *mut Widget,
    count: *mut Widget,
    previous: *mut Widget,
    next: *mut Widget,
}

struct LibraryRow {
    widget: *mut Widget,
    open: *mut Widget,
    title: *mut Widget,
    address: *mut Widget,
    editor: Option<(*mut Widget, *mut Widget)>,
    url: String,
    group: usize,
}

enum RowAction {
    Navigate(usize),
    Remove(usize),
    Edit(*mut Widget, *mut Widget),
    CancelEdit(usize, *mut Widget),
    Save(usize, *mut Widget),
    TurnPage(usize, bool),
    ClearHistory,
    ShowConfirmation(*mut Widget, *mut Widget),
    CancelConfirmation(*mut Widget, *mut Widget),
    RestoreBookmark,
    OpenManager,
    TransferBookmarks { export: bool },
}

impl LibraryWidgets {
    pub(super) fn relabel(&self) {
        self.displayed_star.set(None);
        unsafe {
            crate::desktop::icon::relabel(self.menu, crate::desktop::icon::tip_bookmarks());
        }
    }

    pub(super) unsafe fn new(
        entry: *mut Widget,
        omnibox: *mut Widget,
        anchor: *mut Widget,
    ) -> Self {
        unsafe {
            let star = Icon::Bookmark.button(crate::ui!(
                c"ブックマークに追加 (Ctrl+D)",
                c"Bookmark page (Ctrl+D)"
            ));
            gtk_widget_set_sensitive(star, 0);
            gtk_widget_set_name(star, c"hayate-address-bookmark".as_ptr());
            style_class(star, c"hayate-tool-button");
            gtk_widget_set_halign(star, ALIGN_END);
            gtk_widget_set_valign(star, ALIGN_CENTER);
            gtk_widget_set_margin_end(star, 4);
            gtk_overlay_add_overlay(omnibox, star);

            let popover = gtk_popover_new(anchor);
            gtk_popover_set_modal(popover, 0);
            const POS_BOTTOM: c_int = 3;
            gtk_popover_set_position(popover, POS_BOTTOM);
            gtk_widget_set_name(popover, c"hayate-library".as_ptr());

            let string = g_type_from_name(c"gchararray".as_ptr());
            let columns = [string, string, string];
            let model = gtk_list_store_newv(columns.len() as c_int, columns.as_ptr());
            let completion = gtk_entry_completion_new();
            gtk_entry_completion_set_model(completion, model);
            gtk_entry_completion_set_minimum_key_length(completion, 1);
            gtk_entry_completion_set_text_column(completion, TEXT);
            // Keep plain text for keyboard completion. Render the category separately
            // so long titles cannot push the action out of view.
            gtk_cell_layout_clear(completion);
            for (column, weight, scale) in [(CATEGORY, 600_i32, 0.86_f64), (TEXT, 400, 1.0)] {
                let cell = gtk_cell_renderer_text_new();
                g_object_set(
                    cell,
                    c"weight".as_ptr(),
                    weight,
                    c"scale".as_ptr(),
                    scale,
                    c"xpad".as_ptr(),
                    10u32,
                    c"ypad".as_ptr(),
                    8u32,
                    c"single-paragraph-mode".as_ptr(),
                    1i32,
                    ptr::null::<c_char>(),
                );
                if column == TEXT {
                    g_object_set(cell, c"ellipsize".as_ptr(), 3i32, ptr::null::<c_char>());
                }
                gtk_cell_layout_pack_start(completion, cell, (column == TEXT).into());
                gtk_cell_layout_add_attribute(completion, cell, c"text".as_ptr(), column);
            }
            gtk_entry_completion_set_match_func(completion, history_matches, ptr::null_mut(), None);
            gtk_entry_set_completion(entry, completion);
            g_object_unref(completion.cast());
            g_object_unref(model.cast());

            Self {
                modules: Default::default(),
                suggestions: true,
                bar_compact: false,
                star,
                displayed_star: Cell::new(None),
                menu: ptr::null_mut(),
                default_anchor: anchor,
                popover,
                bookmarks_bar: ptr::null_mut(),
                bookmark_strip: ptr::null_mut(),
                bookmark_buttons: Vec::new(),
                bookmark_label_width: 24,
                entry,
                candidates: Vec::new(),
                engine: Default::default(),
                completion,
                model,
                panel: ptr::null_mut(),
                manager: ptr::null_mut(),
                manager_content: ptr::null_mut(),
                removed_bookmark: None,
                search: ptr::null_mut(),
                groups: ptr::null_mut(),
                bookmark_urls: HashSet::new(),
                actions: Vec::new(),
                rows: Vec::new(),
                panes: Vec::new(),
            }
        }
    }

    pub(super) fn configure(
        &mut self,
        modules: crate::browser::settings::Modules,
        bar: bool,
        layout: *mut Widget,
        toolbar: *mut Widget,
        data: *mut c_void,
    ) {
        self.modules = modules;
        self.set_search_engine(self.engine);
        self.suggestions = modules.suggestions;
        unsafe {
            gtk_widget_set_visible(self.star, modules.bookmarks.into());
        }
        if !self.suggestions {
            self.candidates = Vec::new();
            unsafe {
                gtk_list_store_clear(self.model);
            }
        }
        if modules.bookmarks && bar {
            if self.bookmarks_bar.is_null() {
                self.create_bar(layout, toolbar, data);
            }
        } else if !self.bookmarks_bar.is_null() {
            self.set_bar_visible(false);
            unsafe {
                gtk_widget_destroy(self.bookmarks_bar);
            }
            self.bookmarks_bar = ptr::null_mut();
            self.menu = ptr::null_mut();
            self.bookmark_strip = ptr::null_mut();
            self.bookmark_buttons = Vec::new();
        }
    }

    fn create_bar(&mut self, layout: *mut Widget, toolbar: *mut Widget, data: *mut c_void) {
        unsafe {
            let bookmarks_bar = gtk_box_new(BOX_HORIZONTAL, 4);
            gtk_widget_set_name(bookmarks_bar, c"hayate-bookmarks-bar".as_ptr());
            gtk_widget_set_no_show_all(bookmarks_bar, 1);
            let scroll = gtk_scrolled_window_new(ptr::null_mut(), ptr::null_mut());
            gtk_scrolled_window_set_policy(scroll, POLICY_AUTOMATIC, POLICY_NEVER);
            let bookmark_strip = gtk_box_new(BOX_HORIZONTAL, 4);
            gtk_container_add(scroll, bookmark_strip);
            gtk_box_pack_start(bookmarks_bar, scroll, 1, 1, 0);
            let menu = Icon::Bookmarks.button(crate::desktop::icon::tip_bookmarks());
            style_class(menu, c"hayate-tool-button");
            gtk_box_pack_start(bookmarks_bar, menu, 0, 0, 0);
            gtk_widget_show_all(scroll);
            gtk_widget_show_all(menu);

            gtk_box_pack_start(layout, bookmarks_bar, 0, 0, 0);
            gtk_box_reorder_child(
                layout,
                bookmarks_bar,
                (gtk_widget_get_parent(toolbar) == layout).into(),
            );
            super::drag_ui::connect_bar(bookmarks_bar, data);
            connect(menu, c"clicked", show_library as *const c_void, data);
            self.bookmarks_bar = bookmarks_bar;
            self.menu = menu;
            self.bookmark_strip = bookmark_strip;
        }
        self.set_bar_appearance(self.bar_compact, self.bookmark_label_width as u16);
    }

    pub(super) fn bar_visible(&self) -> bool {
        !self.bookmarks_bar.is_null() && unsafe { gtk_widget_get_visible(self.bookmarks_bar) != 0 }
    }

    pub(super) fn set_bar_visible(&self, visible: bool) {
        if self.bookmarks_bar.is_null() || self.bar_visible() == visible {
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
        self.bar_compact = compact;
        if self.bookmarks_bar.is_null() {
            return;
        }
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
            connect(
                self.entry,
                c"changed",
                address_changed as *const c_void,
                data,
            );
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

    pub(super) fn refresh(&mut self, library: &Library, bookmarks: &[Page], data: *mut c_void) {
        self.bookmark_urls = bookmarks.iter().map(|page| page.url.clone()).collect();
        if !self.bookmarks_bar.is_null() {
            self.refresh_bar(bookmarks, data);
        }
        if !self.suggestions {
            return;
        }
        self.candidates = match library.address_candidates() {
            Ok(candidates) => candidates,
            Err(error) => {
                crate::ui_eprintln!(
                    "アドレス候補を読み取れません: {error}",
                    "Could not read address suggestions: {error}"
                );
                Vec::new()
            }
        };
        self.update_address_candidates();
    }

    pub(super) fn set_search_engine(&mut self, engine: crate::browser::settings::SearchEngine) {
        self.engine = engine;
        let hint = if self.modules.search {
            ctext(&crate::ui_format!(
                "{} で検索、または URL を入力",
                "Search {} or enter a URL",
                engine.label()
            ))
        } else {
            ctext(crate::ui!("URL を入力", "Enter a URL"))
        };
        unsafe { gtk_entry_set_placeholder_text(self.entry, hint.as_ptr()) };
    }

    fn update_address_candidates(&self) {
        if !self.suggestions {
            return;
        }
        let query = unsafe { read_c_string(gtk_entry_get_text(self.entry)) };
        let input = query.trim();
        let query = input.to_lowercase();
        let mut choices = address_actions(input, self.engine.label(), self.modules);
        let mut matches = self
            .candidates
            .iter()
            .filter_map(|page| {
                if query.is_empty() || query.starts_with('@') {
                    return None;
                }
                let title = page.title.to_lowercase();
                let url = page.url.to_lowercase();
                if !query
                    .split_whitespace()
                    .all(|part| title.contains(part) || url.contains(part))
                {
                    return None;
                }
                let address = url
                    .split_once("://")
                    .map_or(url.as_str(), |(_, address)| address);
                let tier = if url == query || address == query {
                    0
                } else if url.starts_with(&query)
                    || address.starts_with(&query)
                    || title.starts_with(&query)
                {
                    1
                } else {
                    2
                };
                Some((tier, page))
            })
            .collect::<Vec<_>>();
        matches.sort_by_key(|(tier, _)| *tier);
        choices.extend(matches.into_iter().take(8).map(|(_, page)| {
            let kind = if self.bookmark_urls.contains(&page.url) {
                crate::ui!("★ ブックマーク", "★ Bookmarks")
            } else {
                crate::ui!("履歴", "History")
            };
            (
                kind.to_string(),
                if page.title == page.url {
                    page.url.clone()
                } else {
                    format!("{}  ·  {}", page.title, page.url)
                },
                page.url.clone(),
            )
        }));
        unsafe {
            gtk_list_store_clear(self.model);
            for (category, label, target) in choices {
                let category = ctext(&category);
                let text = ctext(&label);
                let url = ctext(&target);
                let mut iter = MaybeUninit::<TreeIter>::uninit();
                gtk_list_store_append(self.model, iter.as_mut_ptr());
                gtk_list_store_set(
                    self.model,
                    iter.as_mut_ptr(),
                    TEXT,
                    text.as_ptr(),
                    URL,
                    url.as_ptr(),
                    CATEGORY,
                    category.as_ptr(),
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
            (
                Icon::BookmarkFilled,
                crate::ui!(c"ブックマークを解除 (Ctrl+D)", c"Remove bookmark (Ctrl+D)"),
            )
        } else {
            (
                Icon::Bookmark,
                crate::ui!(c"ブックマークに追加 (Ctrl+D)", c"Bookmark page (Ctrl+D)"),
            )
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
        window: *mut Widget,
        modules: crate::browser::settings::Modules,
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
            let offsets = self
                .panes
                .iter()
                .map(|pane| pane.offset)
                .collect::<Vec<_>>();
            self.panes.clear();
            let expanded = !self.manager.is_null();
            let panel = gtk_box_new(BOX_VERTICAL, 8);
            if expanded {
                gtk_widget_set_margin_start(panel, 12);
                gtk_widget_set_margin_end(panel, 12);
                gtk_widget_set_margin_top(panel, 10);
                gtk_widget_set_margin_bottom(panel, 10);
            }
            let search_label = gtk_label_new(
                crate::ui!(c"履歴とブックマークを検索", c"Search history and bookmarks").as_ptr(),
            );
            gtk_label_set_xalign(search_label, 0.0);
            style_class(search_label, c"hayate-search-title");
            gtk_box_pack_start(panel, search_label, 0, 0, 0);
            let search = gtk_entry_new();
            entry_hint(
                search,
                crate::ui!(c"履歴とブックマークを検索", c"Search history and bookmarks"),
            );
            gtk_entry_set_text(search, ctext(query).as_ptr());
            gtk_entry_set_width_chars(search, 18);
            atk_object_set_name(
                gtk_widget_get_accessible(search),
                crate::ui!(c"履歴とブックマークを検索", c"Search history and bookmarks").as_ptr(),
            );
            gtk_box_pack_start(panel, search, 0, 0, 0);
            let stack = gtk_notebook_new();
            let width = gtk_widget_get_allocated_width(window);
            let height = gtk_widget_get_allocated_height(window);
            if !expanded {
                gtk_widget_set_size_request(
                    stack,
                    (width - super::dpi::px(100)).clamp(super::dpi::px(215), super::dpi::px(420)),
                    -1,
                );
            }
            for (is_history, entries, title, empty) in [
                (
                    false,
                    bookmarks,
                    crate::ui!(c"ブックマーク", c"Bookmarks"),
                    crate::ui!(c"ブックマークはありません", c"No bookmarks"),
                ),
                (
                    true,
                    history,
                    crate::ui!(c"履歴", c"History"),
                    crate::ui!(c"履歴はありません", c"No history"),
                ),
            ] {
                let pane = gtk_box_new(BOX_VERTICAL, 4);
                if !(if is_history {
                    modules.history_list
                } else {
                    modules.bookmarks
                }) {
                    gtk_widget_set_no_show_all(pane, 1);
                }
                let scroll = gtk_scrolled_window_new(ptr::null_mut(), ptr::null_mut());
                gtk_scrolled_window_set_policy(scroll, POLICY_NEVER, POLICY_AUTOMATIC);
                gtk_scrolled_window_set_min_content_height(
                    scroll,
                    if expanded {
                        180
                    } else {
                        (height - super::dpi::px(280))
                            .clamp(super::dpi::px(75), super::dpi::px(250))
                    },
                );
                let list = gtk_box_new(BOX_VERTICAL, 2);
                gtk_container_add(scroll, list);
                gtk_box_pack_start(pane, scroll, 1, 1, 0);
                let group = usize::from(is_history);
                let message = gtk_label_new(if entries.is_empty() {
                    empty.as_ptr()
                } else {
                    crate::ui!(c"一致する項目はありません。", c"No matching items.").as_ptr()
                });
                style_class(message, c"hayate-library-empty");
                gtk_box_pack_start(list, message, 0, 0, 0);
                let pager = gtk_box_new(BOX_HORIZONTAL, 4);
                let previous = action_button(crate::ui!(c"前へ", c"Previous"));
                let next = action_button(crate::ui!(c"次へ", c"Next"));
                let count = gtk_label_new(c"".as_ptr());
                for button in [previous, next] {
                    gtk_widget_set_no_show_all(button, 1);
                    self.add_action(button, RowAction::TurnPage(group, button == next), data);
                }
                gtk_box_pack_start(pager, previous, 0, 0, 0);
                gtk_box_pack_start(pager, count, 1, 1, 0);
                gtk_box_pack_start(pager, next, 0, 0, 0);
                gtk_box_pack_start(pane, pager, 0, 0, 0);
                self.panes.push(LibraryPane {
                    entries: entries
                        .iter()
                        .map(|page| {
                            (
                                page.clone(),
                                format!("{}\n{}", page.title, page.url).to_lowercase(),
                            )
                        })
                        .collect(),
                    matches: Vec::new(),
                    offset: 0,
                    scroll,
                    empty: message,
                    count,
                    previous,
                    next,
                });
                for _ in 0..entries.len().min(PAGE_SIZE) {
                    let slot = self.rows.len();
                    let mut editor_widgets = None;
                    let item = gtk_box_new(BOX_VERTICAL, 2);
                    let row = gtk_box_new(BOX_HORIZONTAL, 3);
                    gtk_box_pack_start(item, row, 0, 0, 0);
                    let open = gtk_button_new();
                    style_class(open, c"hayate-library-row");
                    let text = gtk_label_new(c"".as_ptr());
                    gtk_label_set_xalign(text, 0.0);
                    gtk_label_set_max_width_chars(text, 34);
                    gtk_label_set_ellipsize(text, 3);
                    let details = gtk_box_new(BOX_VERTICAL, 2);
                    let address = gtk_label_new(c"".as_ptr());
                    gtk_label_set_xalign(address, 0.0);
                    gtk_label_set_ellipsize(address, 3);
                    style_class(address, c"hayate-search-address");
                    gtk_box_pack_start(details, text, 0, 0, 0);
                    gtk_box_pack_start(details, address, 0, 0, 0);
                    gtk_container_add(open, details);

                    gtk_box_pack_start(row, open, 1, 1, 0);
                    self.add_action(open, RowAction::Navigate(slot), data);
                    if !is_history {
                        let edit = action_button(crate::ui!(c"名前を編集", c"Edit name"));
                        gtk_box_pack_start(row, edit, 0, 0, 0);
                        let editor = gtk_box_new(BOX_HORIZONTAL, 3);
                        let input = gtk_entry_new();
                        entry_hint(input, crate::ui!(c"ブックマーク名", c"Bookmark name"));
                        gtk_entry_set_max_length(input, 256);
                        gtk_entry_set_width_chars(input, 12);
                        editor_widgets = Some((editor, input));
                        let save = action_button(crate::ui!(c"保存", c"Save"));
                        gtk_box_pack_start(editor, input, 1, 1, 0);
                        gtk_box_pack_start(editor, save, 0, 0, 0);
                        let cancel = action_button(crate::ui!(c"取消", c"Cancel"));
                        gtk_box_pack_start(editor, cancel, 0, 0, 0);
                        self.add_action(cancel, RowAction::CancelEdit(slot, edit), data);
                        gtk_widget_show_all(editor);
                        gtk_widget_set_no_show_all(editor, 1);
                        gtk_widget_set_visible(editor, 0);
                        self.add_action(edit, RowAction::Edit(editor, input), data);
                        self.add_action(save, RowAction::Save(slot, input), data);
                        gtk_box_pack_start(item, editor, 0, 0, 0);
                    }
                    let tooltip = if is_history {
                        crate::ui!(c"この履歴を削除", c"Delete history entry")
                    } else {
                        crate::ui!(c"ブックマークを解除", c"Remove bookmark")
                    };
                    let remove = Icon::Delete.button(tooltip);
                    style_class(remove, c"hayate-tab-close");
                    gtk_box_pack_start(row, remove, 0, 0, 0);
                    self.add_action(remove, RowAction::Remove(slot), data);
                    gtk_box_pack_start(list, item, 0, 0, 0);
                    self.rows.push(LibraryRow {
                        widget: item,
                        open,
                        title: text,
                        address,
                        editor: editor_widgets,
                        url: String::new(),
                        group,
                    });
                }
                if is_history && !entries.is_empty() {
                    let clear =
                        action_button(crate::ui!(c"閲覧履歴を消去…", c"Clear browsing history…"));
                    gtk_box_pack_start(pane, clear, 0, 0, 0);
                    let confirmation = gtk_box_new(BOX_VERTICAL, 6);
                    let warning = gtk_label_new(
                        crate::ui!(c"すべての閲覧履歴と、閉じたタブの復元履歴を消去します。", c"This clears all browsing history and the list of recently closed tabs.").as_ptr(),
                    );
                    gtk_label_set_line_wrap(warning, 1);
                    gtk_box_pack_start(confirmation, warning, 0, 0, 0);
                    let buttons = gtk_box_new(BOX_HORIZONTAL, 4);
                    let cancel = action_button(crate::ui!(c"キャンセル", c"Cancel"));
                    let confirm = action_button(crate::ui!(c"すべて消去", c"Clear all"));
                    style_class(confirm, c"destructive-action");
                    gtk_box_pack_start(buttons, cancel, 1, 1, 0);
                    gtk_box_pack_start(buttons, confirm, 1, 1, 0);
                    gtk_box_pack_start(confirmation, buttons, 0, 0, 0);
                    gtk_box_pack_start(pane, confirmation, 0, 0, 0);
                    gtk_widget_show_all(confirmation);
                    gtk_widget_set_no_show_all(confirmation, 1);
                    gtk_widget_set_visible(confirmation, 0);
                    self.add_action(
                        clear,
                        RowAction::ShowConfirmation(confirmation, cancel),
                        data,
                    );
                    self.add_action(
                        cancel,
                        RowAction::CancelConfirmation(confirmation, clear),
                        data,
                    );
                    self.add_action(confirm, RowAction::ClearHistory, data);
                }
                if !is_history && self.removed_bookmark.is_some() {
                    let undo =
                        action_button(crate::ui!(c"削除しました · 元に戻す", c"Removed · Undo"));
                    gtk_box_pack_start(pane, undo, 0, 0, 0);
                    self.add_action(undo, RowAction::RestoreBookmark, data);
                }
                if !is_history && !super::is_private() {
                    let transfer = gtk_box_new(
                        if width < 470 {
                            BOX_VERTICAL
                        } else {
                            BOX_HORIZONTAL
                        },
                        4,
                    );
                    for (export, label) in [
                        (false, crate::ui!(c"HTML から取り込む…", c"Import HTML…")),
                        (true, crate::ui!(c"HTML に書き出す…", c"Export HTML…")),
                    ] {
                        let button = action_button(label);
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
            if expanded {
                gtk_box_pack_start(self.manager_content, panel, 1, 1, 0);
            } else {
                let manager =
                    action_button(crate::ui!(c"管理ウィンドウで開く…", c"Open in manager…"));
                gtk_box_pack_start(panel, manager, 0, 0, 0);
                self.add_action(manager, RowAction::OpenManager, data);
                gtk_container_add(self.popover, panel);
            }
            gtk_widget_show_all(panel);

            connect(search, c"changed", filter_library as *const c_void, data);
            connect(
                search,
                c"activate",
                open_first_result as *const c_void,
                data,
            );
            gtk_notebook_set_current_page(stack, history_selected.into());
            if expanded {
                gtk_widget_show_all(self.manager);
                gtk_window_present(self.manager);
            } else {
                gtk_popover_popup(self.popover);
            }
            self.filter(query, &offsets);
            gtk_widget_grab_focus(search);
        }
    }

    fn filter(&mut self, query: &str, offsets: &[usize]) {
        let query = query.to_lowercase();
        for group in 0..self.panes.len() {
            let pane = &mut self.panes[group];
            pane.matches = pane
                .entries
                .iter()
                .enumerate()
                .filter_map(|(index, (_, text))| {
                    query
                        .split_whitespace()
                        .all(|word| text.contains(word))
                        .then_some(index)
                })
                .collect();
            let last = pane.matches.len().saturating_sub(1) / PAGE_SIZE * PAGE_SIZE;
            pane.offset = offsets.get(group).copied().unwrap_or(0).min(last);
            self.render_page(group);
        }
    }

    fn render_page(&mut self, group: usize) {
        let pane = &self.panes[group];
        let total = pane.matches.len();
        let end = (pane.offset + PAGE_SIZE).min(total);
        let count = if total > PAGE_SIZE {
            crate::ui_format!(
                "{}–{end} / {total} 件",
                "{}–{end} of {total}",
                pane.offset + 1
            )
        } else {
            crate::ui_format!("{total} 件", "{total} total")
        };
        unsafe {
            gtk_label_set_text(pane.count, ctext(&count).as_ptr());
            gtk_widget_set_visible(pane.empty, (total == 0).into());
            for button in [pane.previous, pane.next] {
                gtk_widget_set_visible(button, (total > PAGE_SIZE).into());
            }
            gtk_widget_set_sensitive(pane.previous, (pane.offset > 0).into());
            gtk_widget_set_sensitive(pane.next, (end < total).into());
            gtk_adjustment_set_value(gtk_scrolled_window_get_vadjustment(pane.scroll), 0.0);
            let mut matches = pane.matches[pane.offset..end].iter();
            for row in self.rows.iter_mut().filter(|row| row.group == group) {
                let Some(&index) = matches.next() else {
                    gtk_widget_set_visible(row.widget, 0);
                    continue;
                };
                let page = &pane.entries[index].0;
                row.url.clone_from(&page.url);
                let title = ctext(&page.title);
                let url = ctext(&page.url);
                gtk_label_set_text(row.title, title.as_ptr());
                gtk_label_set_text(row.address, url.as_ptr());
                gtk_widget_set_tooltip_text(row.open, url.as_ptr());
                if let Some((editor, input)) = row.editor {
                    gtk_widget_set_visible(editor, 0);
                    gtk_entry_set_text(input, title.as_ptr());
                }
                gtk_widget_set_visible(row.widget, 1);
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

    fn refresh_home_sites(&self) {
        if !self.modules.frequent || super::is_private() {
            return;
        }
        let mut sites = None;
        for tab in self.tabs.iter().filter(|tab| tab.show_home_sites) {
            let sites =
                sites.get_or_insert_with(|| self.library.frequent_sites().unwrap_or_default());
            let _ = tab.commands.send(super::Command::HomeSites(
                tab.permission_document,
                sites.clone(),
            ));
        }
    }

    pub(super) fn library_refresh(&mut self) {
        self.refresh_home_sites();
        if !self.modules.bookmarks {
            self.library_widgets
                .refresh(&self.library, &[], self.callbacks);
            return;
        }
        match self.library.entries(true) {
            Ok(bookmarks) => {
                self.library_widgets
                    .refresh(&self.library, &bookmarks, self.callbacks)
            }
            Err(error) => crate::ui_eprintln!(
                "閲覧データを読み取れません: {error}",
                "Could not read browsing data: {error}"
            ),
        }
    }

    pub(super) fn toggle_bookmark(&mut self) {
        if !self.modules.bookmarks {
            return;
        }
        if let Some(page) = self.current_library_page() {
            match self.library.toggle_bookmark(&page) {
                Ok(Some(removed)) => {
                    self.library_widgets.removed_bookmark = Some(removed);
                    self.open_library(false);
                }
                Ok(None) => self.library_refresh(),
                Err(error) => self.library_error(&error),
            }
            self.update_chrome();
        }
    }

    pub(super) fn bookmark_tabs(&mut self) {
        if !self.modules.bookmarks {
            return;
        }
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
            crate::ui!(c"ブックマークを書き出す", c"Export bookmarks")
        } else {
            crate::ui!(c"ブックマークを取り込む", c"Import bookmarks")
        };
        let path = unsafe {
            let chooser = gtk_file_chooser_native_new(
                title.as_ptr(),
                self.window,
                i32::from(export),
                if export {
                    crate::ui!(c"書き出す", c"Export")
                } else {
                    crate::ui!(c"取り込む", c"Import")
                }
                .as_ptr(),
                crate::ui!(c"キャンセル", c"Cancel").as_ptr(),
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
        let enabled = if history_selected {
            self.modules.history_list
        } else {
            self.modules.bookmarks
        };
        if !enabled {
            return;
        }
        for pane in &mut self.library_widgets.panes {
            pane.offset = 0;
        }
        self.show_library(history_selected, "");
    }

    fn open_library_manager(&mut self) {
        if !self.library_widgets.manager.is_null() {
            return;
        }
        unsafe {
            gtk_popover_popdown(self.library_widgets.popover);
            let shell = super::modal::Dialog::new(
                self.window,
                crate::ui!(c"履歴とブックマーク", c"History and bookmarks"),
            );
            let dialog = shell.widget;
            gtk_window_set_modal(dialog, 0);
            gtk_widget_set_name(dialog, c"hayate-library".as_ptr());
            gtk_window_set_destroy_with_parent(dialog, 1);
            let width = (gtk_widget_get_allocated_width(self.window) + super::dpi::px(60))
                .clamp(super::dpi::px(295), super::dpi::px(710));
            let height = gtk_widget_get_allocated_height(self.window).clamp(285, 550);
            gtk_window_set_default_size(dialog, width, height);
            shell.button(crate::ui!(c"閉じる", c"Close"), -6);
            shell.on_response(close_manager, self.callbacks);
            self.library_widgets.manager_content = shell.content;
            self.library_widgets.manager = dialog;
        }
    }

    pub(super) fn show_library(&mut self, history_selected: bool, query: &str) {
        let enabled = if history_selected {
            self.modules.history_list
        } else {
            self.modules.bookmarks
        };
        if !enabled {
            return;
        }
        if unsafe {
            gtk_widget_get_allocated_width(self.window) < 500
                || gtk_widget_get_allocated_height(self.window) < 410
        } {
            self.open_library_manager();
        }
        let history = if self.modules.history_list {
            self.library.entries(false)
        } else {
            Ok(Vec::new())
        };
        let bookmarks = if self.modules.bookmarks {
            self.library.entries(true)
        } else {
            Ok(Vec::new())
        };
        match (history, bookmarks) {
            (Ok(history), Ok(bookmarks)) => unsafe {
                self.library_widgets
                    .refresh(&self.library, &bookmarks, self.callbacks);
                self.library_widgets.show(
                    self.window,
                    self.modules,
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

    pub(super) fn close_library_manager(&mut self) {
        let dialog = std::mem::replace(&mut self.library_widgets.manager, ptr::null_mut());
        if !dialog.is_null() {
            self.library_widgets.panel = ptr::null_mut();
            unsafe { gtk_widget_destroy(dialog) };
        }
    }

    fn library_error(&mut self, error: &impl std::fmt::Display) {
        eprintln!("Hayate: {error}");
        if let Some(index) = self.current() {
            self.tabs[index].status = crate::ui!(
                "閲覧データを更新できませんでした。",
                "Could not update browsing data."
            )
            .into();
        }
        self.update_chrome();
    }
}

extern "C" fn filter_library(entry: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        let query = unsafe { read_c_string(gtk_entry_get_text(entry)) };
        state.library_widgets.filter(&query, &[]);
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
            state.close_library_manager();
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
        return Err(std::io::Error::other(crate::ui!(
            "8 MiB 以下の HTML ファイルを選んでください。",
            "Choose an HTML file up to 8 MiB."
        )));
    }
    let mut input = String::new();
    std::fs::File::open(path)?
        .take(MAX_BYTES + 1)
        .read_to_string(&mut input)?;
    if input.len() as u64 > MAX_BYTES {
        return Err(std::io::Error::other(crate::ui!(
            "HTML ファイルが 8 MiB を超えています。",
            "HTML file exceeds 8 MiB."
        )));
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
        return Err(std::io::Error::other(crate::ui!(
            "1～10,000 件の HTTP(S) ブックマークが必要です。",
            "Expected 1 to 10,000 HTTP(S) bookmarks."
        )));
    }
    Ok(pages)
}

fn export_bookmarks(path: &Path, pages: &[Page]) -> std::io::Result<()> {
    let parent = path.parent().ok_or_else(|| {
        std::io::Error::other(crate::ui!("保存先がありません。", "No destination."))
    })?;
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

fn address_actions(
    input: &str,
    engine: &str,
    modules: crate::browser::settings::Modules,
) -> Vec<(String, String, String)> {
    if input.is_empty() {
        return vec![];
    }
    if input.starts_with('@') {
        let (prefix, query) = input.split_once(char::is_whitespace).unwrap_or((input, ""));
        return [
            (
                "@history",
                crate::ui!("履歴", "History"),
                modules.history_list,
            ),
            (
                "@bookmarks",
                crate::ui!("ブックマーク", "Bookmarks"),
                modules.bookmarks,
            ),
            (
                "@tabs",
                crate::ui!("開いているタブ", "Open tabs"),
                modules.tabs && modules.tab_search,
            ),
        ]
        .into_iter()
        .filter(|(key, _, enabled)| *enabled && key.starts_with(prefix))
        .map(|(key, name, _)| {
            (
                crate::ui_format!("{name}を検索", "Search {name}"),
                format!("{key} {query}"),
                format!("{key} {query}"),
            )
        })
        .collect();
    }
    match crate::browser::resolve_address(input, |term| {
        crate::browser::settings::Settings::default().search_url(term)
    }) {
        Ok((_, Some(_))) if !modules.search => vec![],
        Ok((_, Some(_))) => vec![(
            crate::ui_format!("{engine} で検索", "Search with {engine}"),
            input.into(),
            input.into(),
        )],
        Ok((_, None)) => vec![(crate::ui!("移動", "Go").into(), input.into(), input.into())],
        Err(_) => vec![],
    }
}

extern "C" fn address_changed(_: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        state.library_widgets.update_address_candidates();
        0
    });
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
    let text = text.to_lowercase();
    key.split_whitespace()
        .all(|word| text.contains(word))
        .into()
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
        state.go_value(url);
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
            RowAction::Navigate(slot) => {
                let url = state.library_widgets.rows[*slot].url.clone();
                unsafe { gtk_popover_popdown(state.library_widgets.popover) };
                state.close_library_manager();
                state.navigate(Action::Address(url, None));
            }
            RowAction::TurnPage(group, forward) => {
                let group = *group;
                let pane = &mut state.library_widgets.panes[group];
                if *forward && pane.offset + PAGE_SIZE < pane.matches.len() {
                    pane.offset += PAGE_SIZE;
                } else if !*forward {
                    pane.offset = pane.offset.saturating_sub(PAGE_SIZE);
                }
                state.library_widgets.render_page(group);
            }
            RowAction::Remove(slot) => {
                let row = &state.library_widgets.rows[*slot];
                let url = &row.url;
                let history = row.group == 1;
                let result = if history {
                    state.library.remove_history(url)
                } else {
                    state.library.remove_bookmark(url).map(|removed| {
                        state.library_widgets.removed_bookmark = removed;
                    })
                };
                match result {
                    Ok(()) => {
                        if history {
                            state.refresh_home_sites();
                        }
                        state.show_library(history, &query)
                    }
                    Err(error) => state.library_error(&error),
                }
            }
            RowAction::Edit(editor, input) => unsafe {
                gtk_widget_set_visible(*editor, 1);
                gtk_widget_grab_focus(*input);
            },
            RowAction::CancelEdit(slot, edit) => unsafe {
                let row = &state.library_widgets.rows[*slot];
                if let Some((editor, input)) = row.editor {
                    gtk_widget_set_visible(editor, 0);
                    gtk_entry_set_text(input, gtk_label_get_text(row.title));
                    gtk_widget_grab_focus(*edit);
                }
            },
            RowAction::Save(slot, input) => {
                let url = &state.library_widgets.rows[*slot].url;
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
            RowAction::OpenManager => {
                let history =
                    unsafe { gtk_notebook_get_current_page(state.library_widgets.groups) == 1 };
                state.open_library_manager();
                state.show_library(history, &query);
            }
            RowAction::RestoreBookmark => {
                if let Some(bookmark) = state.library_widgets.removed_bookmark.as_ref() {
                    match state.library.restore_bookmark(bookmark) {
                        Ok(()) => {
                            state.library_widgets.removed_bookmark = None;
                            state.show_library(false, &query);
                        }
                        Err(error) => state.library_error(&error),
                    }
                }
            }
            RowAction::ShowConfirmation(panel, cancel) => unsafe {
                gtk_widget_set_visible(button, 0);
                gtk_widget_set_visible(*panel, 1);
                gtk_widget_grab_focus(*cancel);
            },
            RowAction::CancelConfirmation(panel, clear) => unsafe {
                gtk_widget_set_visible(*panel, 0);
                gtk_widget_set_visible(*clear, 1);
                gtk_widget_grab_focus(*clear);
            },
            RowAction::ClearHistory => match state.library.clear_history() {
                Ok(()) => {
                    state.refresh_home_sites();
                    state.open_library(true)
                }
                Err(error) => state.library_error(&error),
            },
        }
        0
    });
}

extern "C" fn close_manager(_dialog: *mut Widget, _response: c_int, data: *mut c_void) {
    callback(data, |state| {
        state.close_library_manager();
        0
    });
}

#[test]
fn address_actions_distinguish_search_navigation_and_local_commands() {
    let minimal = crate::browser::settings::Modules::minimal();
    assert!(address_actions("@", "Google", minimal).is_empty());
    assert!(address_actions("猫", "Google", minimal).is_empty());
    assert_eq!(address_actions("example.org", "Google", minimal).len(), 1);
    let address_actions =
        |input: &str, engine: &str| address_actions(input, engine, Default::default());
    assert_eq!(address_actions("@", "Google").len(), 3);
    assert_eq!(address_actions("@h 猫", "Google")[0].2, "@history 猫");
    assert!(
        address_actions("example.org", "Google")[0]
            .0
            .starts_with("移動")
    );
    assert!(
        address_actions("? example.org", "Google")[0]
            .0
            .starts_with("Google で検索")
    );
    assert!(
        address_actions("猫 写真", "Google")[0]
            .0
            .starts_with("Google で検索")
    );
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires an isolated GTK display"]
fn gtk_address_actions() {
    unsafe {
        assert_ne!(gtk_init_check(ptr::null_mut(), ptr::null_mut()), 0);
        let window = gtk_window_new(0);
        let overlay = gtk_overlay_new();
        gtk_container_add(window, overlay);
        let entry = gtk_entry_new();
        gtk_container_add(overlay, entry);
        let mut widgets = LibraryWidgets::new(entry, overlay, entry);
        widgets.set_search_engine(crate::browser::settings::SearchEngine::Google);
        gtk_widget_show_all(window);
        for (input, category, target) in [
            ("猫", "Google で検索", "猫"),
            ("@h 猫", "履歴を検索", "@history 猫"),
            ("example.org", "移動", "example.org"),
        ] {
            gtk_entry_set_text(entry, ctext(input).as_ptr());
            widgets.update_address_candidates();
            let mut iter = MaybeUninit::uninit();
            assert_ne!(
                gtk_tree_model_get_iter_first(widgets.model, iter.as_mut_ptr()),
                0
            );
            assert_eq!(column(widgets.model, iter.as_ptr(), CATEGORY), category);
            assert_eq!(column(widgets.model, iter.as_ptr(), URL), target);
        }
        gtk_widget_destroy(window);
    }
}
