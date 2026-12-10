//! Browser-owned confirmation UI; pages cannot delete profile data directly.
use super::{State, callback, connect, ctext, gtk::*, session::Command};
use std::{
    collections::HashSet,
    ffi::{c_int, c_void},
};

static NEXT_REQUEST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

pub(super) struct Dialog {
    widget: *mut Widget,
    site: Option<url::Url>,
    categories: [*mut Widget; 5],
    period: *mut Widget,
    notice: *mut Widget,
    clear: *mut Widget,
    request: u64,
    waiting: HashSet<u64>,
    errors: Vec<String>,
    running: bool,
}

impl Drop for Dialog {
    fn drop(&mut self) {
        unsafe {
            gtk_widget_destroy(self.widget);
        }
    }
}

impl Dialog {
    pub(super) fn complete(&mut self, tab: u64, request: u64, error: Option<String>) {
        if self.request != request || !self.waiting.remove(&tab) {
            return;
        }
        if let Some(error) = error {
            self.errors.push(error);
        }
        self.finish();
    }

    pub(super) fn retain_tabs(&mut self, tabs: &[(u64, bool)]) {
        self.waiting
            .retain(|id| tabs.iter().any(|(tab, online)| id == tab && *online));
        self.finish();
    }

    fn finish(&mut self) {
        if !self.running || !self.waiting.is_empty() {
            return;
        }
        self.running = false;
        let text = if self.errors.is_empty() {
            "選択した閲覧データを消去しました。".into()
        } else {
            format!("一部を消去できませんでした: {}", self.errors.join(" / "))
        };
        unsafe {
            gtk_label_set_text(self.notice, ctext(&text).as_ptr());
            gtk_widget_set_sensitive(self.clear, 1);
        }
    }
}

impl State {
    pub(super) fn show_clear_data(&mut self) {
        self.show_data_dialog(None);
    }

    pub(super) fn show_data_dialog(&mut self, site: Option<url::Url>) {
        if let Some(dialog) = &self.data_dialog {
            unsafe {
                gtk_window_present(dialog.widget);
            }
            return;
        }
        unsafe {
            let widget = gtk_dialog_new();
            let title = if site.is_some() {
                c"サイトデータを消去"
            } else {
                c"閲覧データを消去"
            };
            gtk_window_set_title(widget, title.as_ptr());
            gtk_window_set_transient_for(widget, self.window);
            gtk_window_set_modal(widget, 1);
            gtk_window_set_default_size(widget, 440, -1);
            gtk_dialog_add_button(widget, c"閉じる".as_ptr(), -6);
            let clear = gtk_dialog_add_button(widget, c"消去".as_ptr(), -5);
            gtk_dialog_set_default_response(widget, -6);
            let content = gtk_dialog_get_content_area(widget);
            gtk_widget_set_margin_start(content, 12);
            gtk_widget_set_margin_end(content, 12);
            let scope = site.as_ref().map(|url| format!(
                "{} のデータを選択してください。Cookie の消去は関連するサブドメインにも適用され、ログアウトする場合があります。",
                url.origin().ascii_serialization()
            ));
            let notice = gtk_label_new(scope.as_deref().map(ctext).as_ref().map_or(
                c"消去するデータと期間を選択してください。Cookie を消去するとログアウトします。".as_ptr(),
                |scope| scope.as_ptr()
            ));
            gtk_label_set_line_wrap(notice, 1);
            gtk_label_set_max_width_chars(notice, 48);
            gtk_label_set_xalign(notice, 0.0);
            gtk_box_pack_start(content, notice, 0, 0, 10);
            let period = gtk_combo_box_text_new();
            for label in [c"1 時間", c"24 時間", c"すべて"] {
                gtk_combo_box_text_append_text(period, label.as_ptr());
            }
            gtk_combo_box_set_active(period, 2);
            gtk_box_pack_start(content, period, 0, 0, 4);
            let categories = [
                c"Cookie とログイン状態",
                c"閲覧履歴",
                c"Web Storage（local / session）",
                c"HTTP キャッシュ（全期間）",
                c"ダウンロード履歴（保存したファイルは残ります）",
            ]
            .map(|label| {
                let button = gtk_check_button_new_with_label(label.as_ptr());
                gtk_box_pack_start(content, button, 0, 0, 4);
                button
            });
            connect(
                widget,
                c"response",
                response as *const c_void,
                self.callbacks,
            );
            if site.is_some() {
                gtk_widget_set_no_show_all(period, 1);
                gtk_widget_set_no_show_all(categories[1], 1);
                gtk_widget_set_no_show_all(categories[4], 1);
            }
            self.data_dialog = Some(Dialog {
                widget,
                site,
                categories,
                period,
                notice,
                clear,
                request: 0,
                waiting: HashSet::new(),
                errors: Vec::new(),
                running: false,
            });
            gtk_widget_show_all(widget);
        }
    }

    fn clear_selected_data(&mut self) {
        let Some(dialog) = &mut self.data_dialog else {
            return;
        };
        if dialog.running {
            return;
        }
        let [cookies, history, storage, cache, downloads] = dialog
            .categories
            .map(|widget| unsafe { gtk_toggle_button_get_active(widget) != 0 });
        if !cookies && !history && !storage && !cache && !downloads {
            unsafe {
                gtk_label_set_text(
                    dialog.notice,
                    c"消去するデータを選択してください。".as_ptr(),
                );
            }
            return;
        }
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        let since = match unsafe { gtk_combo_box_get_active(dialog.period) } {
            0 => now - 3600,
            1 => now - 86400,
            _ => 0,
        };
        dialog.request = NEXT_REQUEST.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        dialog.running = true;
        dialog.errors.clear();
        dialog.waiting.clear();
        unsafe {
            gtk_widget_set_sensitive(dialog.clear, 0);
            gtk_label_set_text(dialog.notice, c"閲覧データを消去しています…".as_ptr());
        }
        let origin = dialog
            .site
            .as_ref()
            .map(|url| url.origin().ascii_serialization());
        if cookies {
            let result = match &dialog.site {
                Some(url) => self.cookies.clear_site(url),
                None => self.cookies.clear_since(since),
            };
            if let Err(error) = result {
                dialog.errors.push(error.to_string());
            }
        }
        if history && let Err(error) = self.library.clear_history_since(since) {
            dialog.errors.push(error.to_string());
        }
        if downloads && let Err(error) = self.downloads.clear_history_since(&self.library, since) {
            dialog.errors.push(error.to_string());
        }
        if storage && let Some(profile) = &self.extension_profile {
            let store = crate::browser::storage::Store::persistent(
                profile.join("webstorage/local.sqlite3"),
            );
            let result = match &origin {
                Some(origin) => store.clear_origin(origin),
                None => store.clear_since(since),
            };
            if result.is_err() {
                dialog.errors.push("Web Storage を消去できません".into());
            }
        }
        if storage && super::is_private() {
            let result = match &origin {
                Some(origin) => self.private_storage.clear_origin(origin),
                None => self.private_storage.clear_since(since),
            };
            if result.is_err() {
                dialog
                    .errors
                    .push("プライベートウィンドウの Web Storage を消去できません".into());
            }
        }
        for tab in &self.tabs {
            if tab.engine_online && !tab.engine.is_closed() && (storage || cache) {
                if tab
                    .commands
                    .send(Command::ClearData {
                        request: dialog.request,
                        since,
                        origin: origin.clone(),
                        storage,
                        cache,
                    })
                    .is_ok()
                {
                    dialog.waiting.insert(tab.id);
                } else {
                    dialog.errors.push("タブに消去要求を送れません".into());
                }
            }
        }
        dialog.finish();
        self.library_refresh();
    }
}

extern "C" fn response(widget: *mut Widget, result: c_int, data: *mut c_void) {
    callback(data, |state| {
        if state
            .data_dialog
            .as_ref()
            .is_none_or(|dialog| dialog.widget != widget)
        {
            return 0;
        }
        if result == -5 {
            state.clear_selected_data();
        } else {
            state.data_dialog.take();
        }
        0
    });
}
