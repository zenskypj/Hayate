use super::*;
use std::ffi::CStr;

pub(super) struct Picker {
    pub root: *mut Widget,
    pub button: *mut Widget,
    pub list: *mut Widget,
    scroll: *mut Widget,
    pub search: *mut Widget,
    empty: *mut Widget,
    name: &'static CStr,
    label: *mut Widget,
    selected: std::cell::Cell<i32>,
}

impl Picker {
    pub fn new(stack: *mut Widget, name: &'static CStr, title: &CStr) -> Self {
        unsafe {
            let root = gtk_box_new(BOX_VERTICAL, 4);
            let button = gtk_button_new();
            gtk_widget_set_tooltip_text(button, title.as_ptr());
            let row = gtk_box_new(BOX_HORIZONTAL, 6);
            let label = gtk_label_new(c"".as_ptr());
            gtk_label_set_xalign(label, 0.);
            gtk_label_set_ellipsize(label, 3);
            gtk_label_set_max_width_chars(label, 21);
            gtk_box_pack_start(row, label, 1, 1, 0);
            gtk_box_pack_start(row, Icon::Next.image(18), 0, 0, 0);
            gtk_container_add(button, row);
            gtk_box_pack_start(root, button, 0, 0, 0);
            let layer = gtk_box_new(BOX_VERTICAL, super::super::dpi::px(10));
            style_class(layer, c"ai-sheet");
            gtk_stack_add_named(stack, layer, name.as_ptr());
            self::label(layer, title, c"ai-heading");
            let search = gtk_entry_new();
            entry_hint(search, crate::ui!(c"候補を検索", c"Search options"));
            gtk_entry_set_max_length(search, 128);
            gtk_box_pack_start(layer, search, 0, 0, 0);
            let empty = self::label(
                layer,
                crate::ui!(c"候補がありません", c"No results"),
                c"ai-subtitle",
            );
            gtk_widget_set_no_show_all(empty, 1);
            let list = gtk_list_box_new();
            let scroll = gtk_scrolled_window_new(ptr::null_mut(), ptr::null_mut());
            gtk_scrolled_window_set_policy(scroll, POLICY_NEVER, POLICY_AUTOMATIC);

            gtk_container_add(scroll, list);
            gtk_list_box_set_adjustment(list, gtk_scrolled_window_get_vadjustment(scroll));
            gtk_box_pack_start(layer, scroll, 1, 1, 0);
            Self {
                search,
                empty,
                name,
                selected: std::cell::Cell::new(-1),
                root,
                button,
                label,
                list,
                scroll,
            }
        }
    }

    pub fn fill<'a>(&self, items: impl IntoIterator<Item = &'a str>, selected: usize) {
        unsafe {
            self.selected.set(-1);
            loop {
                let row = gtk_list_box_get_row_at_index(self.list, 0);
                if row.is_null() {
                    break;
                }
                gtk_widget_destroy(row);
            }
            gtk_label_set_text(self.label, crate::ui!(c"未選択", c"Not selected").as_ptr());
            for (index, item) in items.into_iter().enumerate() {
                let label = gtk_label_new(ctext(item).as_ptr());
                gtk_label_set_xalign(label, 0.);
                gtk_label_set_line_wrap(label, 1);
                gtk_label_set_line_wrap_mode(label, 2);
                gtk_label_set_max_width_chars(label, 48);
                gtk_list_box_insert(self.list, label, -1);
                if index == selected {
                    self.selected.set(index as i32);
                    gtk_list_box_select_row(
                        self.list,
                        gtk_list_box_get_row_at_index(self.list, index as i32),
                    );
                    gtk_label_set_text(self.label, ctext(item).as_ptr());
                }
            }
            gtk_widget_show_all(self.list);
        }
    }
    fn filter(&self) {
        unsafe {
            let query = read_c_string(gtk_entry_get_text(self.search)).to_lowercase();
            let mut found = false;
            for index in 0.. {
                let row = gtk_list_box_get_row_at_index(self.list, index);
                if row.is_null() {
                    break;
                }
                let name = read_c_string(gtk_label_get_text(gtk_bin_get_child(row))).to_lowercase();
                let visible = query.split_whitespace().all(|word| name.contains(word));
                gtk_widget_set_visible(row, visible.into());
                found |= visible;
            }
            gtk_widget_set_visible(self.empty, (!found).into());
            gtk_adjustment_set_value(gtk_scrolled_window_get_vadjustment(self.scroll), 0.);
        }
    }
    pub fn index(&self) -> i32 {
        self.selected.get()
    }
}
pub(super) fn label(parent: *mut Widget, text: &CStr, class: &CStr) -> *mut Widget {
    unsafe {
        let label = gtk_label_new(text.as_ptr());
        gtk_label_set_line_wrap(label, 1);
        gtk_label_set_line_wrap_mode(label, 2);
        gtk_label_set_max_width_chars(label, 24);
        gtk_label_set_xalign(label, 0.);
        style_class(label, class);
        gtk_box_pack_start(parent, label, 0, 0, 0);
        label
    }
}
pub(super) fn page(stack: *mut Widget, id: &CStr, title: &CStr) -> *mut Widget {
    unsafe {
        let scroll = gtk_scrolled_window_new(ptr::null_mut(), ptr::null_mut());
        gtk_scrolled_window_set_policy(scroll, POLICY_NEVER, POLICY_AUTOMATIC);
        let content = gtk_box_new(BOX_VERTICAL, 10);
        style_class(content, c"ai-sheet");
        gtk_container_add(scroll, content);
        gtk_stack_add_named(stack, scroll, id.as_ptr());
        let brand = gtk_box_new(BOX_HORIZONTAL, 8);
        gtk_box_pack_start(brand, assistant_mark(), 0, 0, 0);
        label(brand, title, c"ai-heading");
        gtk_box_pack_start(content, brand, 0, 0, 4);
        content
    }
}
pub(super) fn card(parent: *mut Widget) -> *mut Widget {
    unsafe {
        let box_ = gtk_box_new(BOX_VERTICAL, 8);
        style_class(box_, c"ai-card");
        gtk_box_pack_start(parent, box_, 0, 0, 0);
        box_
    }
}
pub(super) fn action(parent: *mut Widget, title: &CStr) -> *mut Widget {
    unsafe {
        let button = action_button(title);
        style_class(button, c"ai-primary");
        gtk_box_pack_start(parent, button, 0, 0, 3);
        button
    }
}

pub(super) struct Panels {
    pub stack: *mut Widget,
    pub back: *mut Widget,
    pub language: Picker,
    pub custom: *mut Widget,
    pub inline: *mut Widget,
    pub translate: *mut Widget,
    pub source: *mut Widget,
    pub origin: *mut Widget,
    pub local_origin: *mut Widget,
    pub local_read: *mut Widget,
    pub share: *mut Widget,
    pub share_session: *mut Widget,
    pub revoke: *mut Widget,
    pub checks: [*mut Widget; 6],
    pub all: *mut Widget,
    pub clear: *mut Widget,
    pub apply: *mut Widget,
    pub grant: *mut Widget,
    pub pending: Option<(TabTarget, String, bool)>,
    pub return_to: &'static CStr,
    pub current: &'static CStr,
}

impl Panels {
    pub fn new(stack: *mut Widget, back: *mut Widget) -> Self {
        unsafe {
            let translation = page(stack, c"translate", crate::ui!(c"翻訳", c"Translation"));
            let source = label(
                translation,
                crate::ui!(c"このページを翻訳", c"Translate this page"),
                c"ai-subtitle",
            );
            let choices = card(translation);
            label(
                choices,
                crate::ui!(c"翻訳先", c"Translate into"),
                c"ai-caption",
            );
            let language = Picker::new(
                stack,
                c"languages",
                crate::ui!(c"翻訳先", c"Translate into"),
            );
            language.fill(languages().iter().copied(), 0);
            gtk_box_pack_start(choices, language.root, 0, 0, 0);
            label(
                choices,
                crate::ui!(c"自由入力（優先）", c"Custom language (takes priority)"),
                c"ai-caption",
            );
            let custom = gtk_entry_new();
            entry_hint(
                custom,
                crate::ui!(c"例：イギリス英語", c"Example: British English"),
            );
            gtk_entry_set_max_length(custom, 80);
            gtk_box_pack_start(choices, custom, 0, 0, 0);
            let translate = action(
                translation,
                crate::ui!(c"サイドバーで翻訳", c"Translate in sidebar"),
            );
            let inline = action(translation, crate::ui!(c"ページ内で読む", c"Read on page"));
            gtk_widget_set_no_show_all(inline, 1);

            let local = page(
                stack,
                c"local-read",
                crate::ui!(c"端末内で要約", c"Summarize on device"),
            );
            let local_origin = label(local, c"", c"ai-caption");
            label(local, crate::ui!(c"表示中の本文を最大24,000文字読み、原文から要点を抜粋します。外部には送信しません。", c"Reads up to 24,000 characters and extracts key passages locally. Nothing is sent externally."), c"ai-subtitle");
            let local_read = action(local, crate::ui!(c"今回のみ読み取る", c"Read once"));
            let consent = page(
                stack,
                c"share",
                crate::ui!(c"本文の共有", c"Share page text"),
            );
            let details = card(consent);
            let origin = label(details, c"", c"ai-caption");
            label(
                details,
                crate::ui!(
                    c"選択中の AI に本文のみ送信（最大24,000文字）",
                    c"Send only text to the selected AI (up to 24,000 characters)"
                ),
                c"ai-subtitle",
            );
            let share = action(consent, crate::ui!(c"今回のみ共有", c"Share once"));
            let share_session =
                action_button(crate::ui!(c"このセッションでは許可", c"Allow this session"));
            gtk_box_pack_start(consent, share_session, 0, 0, 0);
            label(
                consent,
                crate::ui!(
                    c"このサイトのみ。新規会話・サイドバー終了で解除。",
                    c"This site only. Ends with a new chat or when the sidebar closes."
                ),
                c"ai-subtitle",
            );
            let permissions = page(
                stack,
                c"access",
                crate::ui!(c"操作と権限", c"Actions and permissions"),
            );
            label(
                permissions,
                crate::ui!(c"このウィンドウのタスク用", c"For tasks in this window"),
                c"ai-subtitle",
            );
            let options = card(permissions);
            let checks = permission_rows().map(|(title, description)| {
                let check = check_button(title);
                gtk_box_pack_start(options, check, 0, 0, 0);
                let hint = label(options, description, c"hayate-agent-hint");
                gtk_widget_set_margin_start(hint, 24);
                check
            });
            let row = gtk_box_new(BOX_HORIZONTAL, 6);
            gtk_box_pack_start(permissions, row, 0, 0, 0);
            let all = action_button(crate::ui!(c"すべて許可…", c"Allow all…"));
            let clear = action_button(crate::ui!(c"全解除", c"Clear all"));
            for button in [all, clear] {
                gtk_box_pack_start(row, button, 1, 1, 0);
            }
            let apply = action(permissions, crate::ui!(c"適用する", c"Apply"));
            let revoke = action_button(crate::ui!(
                c"セッションの許可を解除",
                c"Revoke session access"
            ));
            gtk_box_pack_start(permissions, revoke, 0, 0, 0);
            let warning = page(
                stack,
                c"warning",
                crate::ui!(c"すべて許可する？", c"Allow everything?"),
            );
            label(card(warning), warning_text(), c"ai-subtitle");
            let grant = action(
                warning,
                crate::ui!(c"すべての権限を許可", c"Allow all permissions"),
            );
            style_class(grant, c"ai-danger");
            Self {
                stack,
                back,
                language,
                custom,
                inline,
                translate,
                source,
                origin,
                share,
                share_session,
                local_read,
                local_origin,
                revoke,
                checks,
                all,
                clear,
                apply,
                grant,
                pending: None,
                return_to: c"chat",
                current: c"chat",
            }
        }
    }
}
impl Sidebar {
    pub(super) fn pickers(&self) -> [&Picker; 4] {
        [
            &self.provider_control,
            &self.model_control,
            &self.account_picker,
            &self.panels.language,
        ]
    }
    pub(in crate::desktop) fn close_picker(&self) -> bool {
        unsafe {
            if let Some(picker) = self
                .pickers()
                .into_iter()
                .find(|p| gtk_widget_get_mapped(p.search) != 0)
            {
                gtk_stack_set_visible_child_name(self.panels.stack, self.panels.current.as_ptr());
                gtk_widget_grab_focus(picker.button);
                return true;
            }
        }
        false
    }
    pub(super) fn navigate(&mut self, id: &'static CStr) {
        if self.panels.current == c"models" && id != c"models" {
            self.flush_model();
        }
        self.panels.return_to = if id == c"warning" {
            c"access"
        } else if id == c"share" && self.panels.current == c"translate" {
            c"translate"
        } else {
            c"chat"
        };
        self.panels.current = id;
        if id != c"local-read" {
            self.consent = None;
        }
        if id != c"share" {
            self.panels.pending = None;
        }
        let chat = id == c"chat";
        unsafe {
            gtk_stack_set_visible_child_name(self.panels.stack, id.as_ptr());
            gtk_widget_set_visible(self.connection_toggle, (chat && !self.local).into());
            gtk_widget_set_visible(self.local_title, (chat && self.local).into());
            gtk_widget_set_visible(self.new_chat, chat.into());
            gtk_widget_set_visible(self.panels.back, (!chat).into());
            // Personalization also runs when the sidebar is mounted but closed.
            if chat && gtk_widget_get_mapped(self.root) != 0 {
                gtk_widget_grab_focus(self.prompt);
            }
        }
    }
}
pub(super) extern "C" fn expand(widget: *mut Widget, data: *mut c_void) {
    callback(data, |state| unsafe {
        if let Some(picker) = state
            .agent
            .pickers()
            .into_iter()
            .find(|p| p.button == widget)
        {
            gtk_entry_set_text(picker.search, c"".as_ptr());
            picker.filter();
            gtk_stack_set_visible_child_name(state.agent.panels.stack, picker.name.as_ptr());
            gtk_widget_grab_focus(picker.search);
        }
        0
    });
}
pub(super) extern "C" fn filter(entry: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        if let Some(picker) = state
            .agent
            .pickers()
            .into_iter()
            .find(|p| p.search == entry)
        {
            picker.filter();
        }
        0
    });
}
pub(super) extern "C" fn accept_filter(entry: *mut Widget, data: *mut c_void) {
    let mut choice = None;
    callback(data, |state| unsafe {
        if let Some(picker) = state
            .agent
            .pickers()
            .into_iter()
            .find(|p| p.search == entry)
        {
            for index in 0.. {
                let row = gtk_list_box_get_row_at_index(picker.list, index);
                if row.is_null() {
                    break;
                }
                if gtk_widget_get_visible(row) != 0 {
                    choice = Some((picker.list, row));
                    break;
                }
            }
        }
        0
    });
    if let Some((list, row)) = choice {
        choose(list, row, data)
    }
}
pub(super) extern "C" fn choose(list: *mut Widget, row: *mut Widget, data: *mut c_void) {
    callback(data, |state| unsafe {
        let sidebar = &mut *state.agent;
        let Some(picker) = sidebar
            .pickers()
            .into_iter()
            .find(|picker| picker.list == list)
        else {
            return 0;
        };
        gtk_list_box_select_row(list, row);
        let index = gtk_list_box_row_get_index(row) as usize;
        picker.selected.set(index as i32);
        let label = gtk_bin_get_child(row);
        gtk_label_set_text(picker.label, gtk_label_get_text(label));
        sidebar.close_picker();
        gtk_widget_grab_focus(picker.button);
        if list == sidebar.provider_control.list {
            if let Some(&provider) = Provider::ALL.get(index)
                && provider != sidebar.provider
            {
                sidebar.flush_model();
                sidebar.provider = provider;
                sidebar.model_dirty = true;
                sidebar.catalog = None;

                sidebar.set_models(Vec::new());
                sidebar.show_connection();
                sidebar.load_models();
            }
        } else if list == sidebar.model_control.list {
            gtk_entry_set_text(sidebar.manual_model, c"".as_ptr());
            if let Some(id) = sidebar.models.get(index) {
                let options = sidebar.connections.entry(sidebar.provider).or_default();
                options.manual_model.clear();
                options.selected_model.clone_from(id);
                sidebar.model_dirty = true;
                sidebar.flush_model();
            }
            sidebar.session_grants.clear();
            sidebar.history.clear();
            sidebar.update_model_name();
        } else if list == sidebar.account_picker.list {
            sidebar.choose_account(index);
        } else {
            gtk_entry_set_text(sidebar.panels.custom, c"".as_ptr());
        }
        0
    });
}
fn warning_text() -> &'static CStr {
    crate::ui!(c"AI と共有する情報\n・ページの本文や画像、タブのタイトルと URL\n・閲覧履歴、ブックマーク、ダウンロード名と日時\n・ブラウザ設定（保存前に毎回確認）\n\nタブの開閉・グループ変更は確認なし。\nタブを閉じると未保存の入力を失う場合があります。\n\nこのウィンドウでは接続先の変更後も許可が継続。\n送信済みの情報は取り消せません。", c"Information shared with AI\n• Page text and images, tab titles and URLs\n• History, bookmarks, download names and times\n• Browser settings (asks before each save)\n\nTabs can open, close and change groups without confirmation.\nClosing a tab may discard unsaved input.\n\nAccess persists in this window even if the provider changes.\nYou cannot recall information already sent.")
}
fn permission_rows() -> [(&'static CStr, &'static CStr); 6] {
    crate::ui!(
        [
            (
                c"タブ・ページ操作",
                c"タブの開閉・整理は確認なし。ページ操作には本文共有が必要。",
            ),
            (c"ページ内容", c"本文・画像・タブ名・URL"),
            (c"閲覧履歴", c"検索可。削除は毎回確認。"),
            (c"ブックマーク", c"検索可。追加・編集・削除は毎回確認。"),
            (c"ダウンロード履歴", c"完了したファイル名・日時のみ"),
            (c"ブラウザ設定", c"外観・タブ・検索など。変更は毎回確認。"),
        ],
        [
            (
                c"Tab and page actions",
                c"Tab changes need no confirmation. Page actions require text sharing.",
            ),
            (c"Page content", c"Text, images, tab titles and URLs"),
            (
                c"Browsing history",
                c"Search allowed. Always ask before deleting."
            ),
            (
                c"Bookmarks",
                c"Search allowed. Always ask before edits, additions or removal."
            ),
            (c"Download history", c"Completed file names and times only"),
            (
                c"Browser settings",
                c"Appearance, tabs and search. Always ask before changes."
            ),
        ]
    )
}
pub(super) fn languages() -> &'static [&'static str] {
    crate::ui!(
        &[
            "日本語",
            "英語",
            "中国語（簡体字）",
            "中国語（繁体字）",
            "韓国語",
            "フランス語",
            "ドイツ語",
            "スペイン語",
            "イタリア語",
            "ポルトガル語",
            "ポルトガル語（ブラジル）",
            "ロシア語",
            "アラビア語",
            "ヒンディー語",
            "ベンガル語",
            "インドネシア語",
            "ベトナム語",
            "タイ語",
            "マレー語",
            "フィリピノ語",
            "トルコ語",
            "オランダ語",
            "スウェーデン語",
            "ノルウェー語",
            "デンマーク語",
            "フィンランド語",
            "アイスランド語",
            "ポーランド語",
            "ウクライナ語",
            "チェコ語",
            "スロバキア語",
            "ハンガリー語",
            "ルーマニア語",
            "ギリシャ語",
            "ブルガリア語",
            "クロアチア語",
            "セルビア語",
            "リトアニア語",
            "ラトビア語",
            "エストニア語",
            "スロベニア語",
            "カタルーニャ語",
            "ヘブライ語",
            "ペルシャ語",
            "ウルドゥー語",
            "スワヒリ語",
            "タミル語",
            "テルグ語",
            "ネパール語",
            "モンゴル語",
            "ミャンマー語",
            "クメール語",
            "ラオ語",
            "広東語",
            "やさしい日本語",
        ],
        &[
            "Japanese",
            "English",
            "Chinese (Simplified)",
            "Chinese (Traditional)",
            "Korean",
            "French",
            "German",
            "Spanish",
            "Italian",
            "Portuguese",
            "Portuguese (Brazil)",
            "Russian",
            "Arabic",
            "Hindi",
            "Bengali",
            "Indonesian",
            "Vietnamese",
            "Thai",
            "Malay",
            "Filipino",
            "Turkish",
            "Dutch",
            "Swedish",
            "Norwegian",
            "Danish",
            "Finnish",
            "Icelandic",
            "Polish",
            "Ukrainian",
            "Czech",
            "Slovak",
            "Hungarian",
            "Romanian",
            "Greek",
            "Bulgarian",
            "Croatian",
            "Serbian",
            "Lithuanian",
            "Latvian",
            "Estonian",
            "Slovenian",
            "Catalan",
            "Hebrew",
            "Persian",
            "Urdu",
            "Swahili",
            "Tamil",
            "Telugu",
            "Nepali",
            "Mongolian",
            "Burmese",
            "Khmer",
            "Lao",
            "Cantonese",
            "Easy Japanese",
        ]
    )
}
