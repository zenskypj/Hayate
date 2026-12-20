use std::{
    collections::VecDeque,
    ffi::{CStr, c_int, c_void},
    path::PathBuf,
    ptr,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, TryRecvError},
    },
    thread::{self, JoinHandle},
};

use crate::browser::download::Download;

use super::{Icon, callback, connect, ctext, gtk::*, library::Library, style_class};

const MAX_ACTIVE: usize = 6;
const MAX_RECENT: usize = 20;
const SAVE: c_int = 1;
const ACCEPT: c_int = -3;

#[derive(Default)]
pub(super) struct Downloads {
    pub(super) button: *mut Widget,
    scroll: *mut Widget,
    pub(super) panel: *mut Widget,
    list: *mut Widget,
    notice: *mut Widget,
    history: bool,
    items: VecDeque<Item>,
    pending: VecDeque<Download>,
    choosing: Option<(Download, *mut Widget)>,
    response: Option<Option<PathBuf>>,
}

struct Item {
    row: *mut Widget,
    status: *mut Widget,
    cancel: *mut Widget,
    reveal: *mut Widget,
    forget: *mut Widget,
    path: PathBuf,
    completed_at: Option<i64>,
    transfer: Option<Transfer>,
    last_progress: u64,
    total: Option<u64>,
}

struct Transfer {
    cancelled: Arc<AtomicBool>,
    bytes: Arc<AtomicU64>,
    result: Receiver<std::io::Result<()>>,
    worker: JoinHandle<()>,
}

impl Downloads {
    pub(super) fn active(&self) -> bool {
        !self.pending.is_empty()
            || self.choosing.is_some()
            || self.items.iter().any(|item| item.transfer.is_some())
    }

    pub(super) fn release(&mut self) {
        if !self.button.is_null() {
            unsafe {
                gtk_widget_destroy(self.panel);
                gtk_widget_destroy(self.button);
            }
            *self = Self::default();
        }
    }

    pub(super) unsafe fn new(toolbar: *mut Widget) -> Self {
        unsafe {
            let button = Icon::Download.button(crate::desktop::icon::tip_download());
            style_class(button, c"hayate-tool-button");
            gtk_box_pack_start(toolbar, button, 0, 0, 0);

            let panel = gtk_popover_new(button);
            gtk_popover_set_modal(panel, 0);
            gtk_widget_set_name(panel, c"hayate-downloads".as_ptr());
            let content = gtk_box_new(BOX_VERTICAL, 6);
            let notice = gtk_label_new(
                crate::ui!(c"ダウンロードはまだありません", c"No downloads yet").as_ptr(),
            );
            gtk_box_pack_start(content, notice, 0, 0, 0);
            let scroll = gtk_scrolled_window_new(ptr::null_mut(), ptr::null_mut());
            gtk_scrolled_window_set_policy(scroll, POLICY_NEVER, POLICY_AUTOMATIC);
            let list = gtk_box_new(BOX_VERTICAL, 4);
            gtk_container_add(scroll, list);
            gtk_box_pack_start(content, scroll, 1, 1, 0);
            gtk_container_add(panel, content);
            Self {
                button,
                panel,
                scroll,
                list,
                notice,
                history: false,
                items: VecDeque::new(),
                pending: VecDeque::new(),
                choosing: None,
                response: None,
            }
        }
    }

    pub unsafe fn connect(&self, data: *mut c_void) {
        unsafe { connect(self.button, c"clicked", open as *const c_void, data) }
    }

    pub fn show(&self) {
        if self.panel.is_null() {
            return;
        }
        unsafe {
            let window = gtk_widget_get_toplevel(self.button);
            let width = (gtk_widget_get_allocated_width(window) - super::dpi::px(48))
                .clamp(super::dpi::px(210), super::dpi::px(380));
            let height = (gtk_widget_get_allocated_height(window) - super::dpi::px(165))
                .clamp(super::dpi::px(84), super::dpi::px(225));
            gtk_widget_set_size_request(self.scroll, width, height);
            gtk_widget_show_all(self.panel);
            for item in &self.items {
                item.show_controls();
            }
            gtk_popover_popup(self.panel);
        }
    }

    pub fn popdown(&self) {
        if !self.panel.is_null() {
            unsafe { gtk_popover_popdown(self.panel) }
        }
    }

    pub(super) fn close_if_open(&self) -> bool {
        super::close_visible_panel(self.panel)
    }

    pub fn enqueue(&mut self, download: Download) {
        let active = self
            .items
            .iter()
            .filter(|item| item.transfer.is_some())
            .count();
        if active + self.pending.len() + usize::from(self.choosing.is_some()) >= MAX_ACTIVE {
            unsafe {
                gtk_label_set_text(
                    self.notice,
                    crate::ui!(
                        c"同時ダウンロードの上限に達しました",
                        c"Concurrent download limit reached"
                    )
                    .as_ptr(),
                )
            };
            self.show();
        } else {
            self.pending.push_back(download);
        }
    }

    fn choose(&mut self, parent: *mut Widget, data: *mut c_void) {
        if self.choosing.is_some() {
            return;
        }
        let Some(download) = self.pending.pop_front() else {
            return;
        };
        unsafe {
            let dialog = gtk_file_chooser_native_new(
                if super::is_private() {
                    crate::ui!(c"ファイルを保存 — プライベートウィンドウを閉じても保存したファイルは残ります", c"Save file — Saved files remain after you close private windows")
                        .as_ptr()
                } else {
                    crate::ui!(c"ファイルを保存", c"Save file").as_ptr()
                },
                parent,
                SAVE,
                crate::ui!(c"保存", c"Save").as_ptr(),
                crate::ui!(c"キャンセル", c"Cancel").as_ptr(),
            );
            const USER_DOWNLOAD_DIRECTORY: c_int = 2;
            let directory = g_get_user_special_dir(USER_DOWNLOAD_DIRECTORY);
            if !directory.is_null() {
                let folder = g_file_new_for_path(directory);
                gtk_file_chooser_set_current_folder_file(dialog, folder, ptr::null_mut());
                g_object_unref(folder.cast());
            }
            gtk_file_chooser_set_current_name(dialog, ctext(&download.name).as_ptr());
            gtk_file_chooser_set_do_overwrite_confirmation(dialog, 1);
            connect(dialog, c"response", choose_response as *const c_void, data);
            self.choosing = Some((download, dialog));
            gtk_native_dialog_show(dialog);
        }
    }

    fn response(&mut self, dialog: *mut Widget, response: c_int) {
        if self
            .choosing
            .as_ref()
            .is_some_and(|(_, chooser)| *chooser == dialog)
        {
            self.response = Some(if response == ACCEPT {
                selected_path(dialog)
            } else {
                None
            });
        }
    }

    pub fn configure_history(&mut self, enabled: bool, library: &Library, data: *mut c_void) {
        let enabled = enabled && !super::is_private();
        if self.history == enabled {
            return;
        }
        self.history = enabled;
        self.remove_history_rows(|_| true);
        self.update_notice();
        if !enabled {
            return;
        }
        match library.download_history(MAX_RECENT) {
            Ok(entries) => {
                for (entry, completed_at) in entries.into_iter().rev() {
                    if let Some(path) = url::Url::parse(&entry)
                        .ok()
                        .and_then(|url| url.to_file_path().ok())
                    {
                        let item = self.row(path, Some(completed_at), None, data);
                        self.items.push_front(item);
                    }
                }
            }
            Err(error) => crate::ui_eprintln!(
                "ダウンロード履歴を読み込めません: {error}",
                "Could not read download history: {error}"
            ),
        }
    }

    fn row(
        &self,
        path: PathBuf,
        completed_at: Option<i64>,
        total: Option<u64>,
        data: *mut c_void,
    ) -> Item {
        unsafe {
            let row = gtk_box_new(BOX_HORIZONTAL, 3);
            let lines = gtk_box_new(BOX_VERTICAL, 2);
            let name = gtk_label_new(
                ctext(&path.file_name().unwrap_or_default().to_string_lossy()).as_ptr(),
            );
            let status = gtk_label_new(
                if completed_at.is_some() {
                    crate::ui!(c"保存済み", c"Saved")
                } else {
                    crate::ui!(c"保存中…", c"Saving…")
                }
                .as_ptr(),
            );
            let cancel = action_button(crate::ui!(c"中止", c"Cancel"));
            let reveal = action_button(crate::ui!(c"フォルダー", c"Folder"));
            let forget = Icon::Delete.button(crate::ui!(
                c"このダウンロード履歴を消去",
                c"Remove from download history"
            ));
            gtk_label_set_xalign(name, 0.0);
            gtk_label_set_xalign(status, 0.0);
            gtk_label_set_ellipsize(name, 3);
            gtk_label_set_ellipsize(status, 3);
            gtk_label_set_max_width_chars(name, 34);
            gtk_label_set_max_width_chars(status, 34);
            gtk_box_pack_start(lines, name, 0, 0, 0);
            gtk_box_pack_start(lines, status, 0, 0, 0);
            gtk_box_pack_start(row, lines, 1, 1, 0);
            for button in [cancel, reveal, forget] {
                gtk_box_pack_start(row, button, 0, 0, 0);
            }
            gtk_box_pack_start(self.list, row, 0, 0, 0);
            gtk_box_reorder_child(self.list, row, 0);
            gtk_widget_set_tooltip_text(name, ctext(&path.to_string_lossy()).as_ptr());
            connect(cancel, c"clicked", cancel_item as *const c_void, data);
            connect(reveal, c"clicked", reveal_item as *const c_void, data);
            connect(forget, c"clicked", forget_item as *const c_void, data);
            gtk_widget_show_all(row);
            gtk_label_set_text(
                self.notice,
                crate::ui!(c"ダウンロード", c"Downloads").as_ptr(),
            );
            let item = Item {
                row,
                status,
                cancel,
                reveal,
                forget,
                path,
                completed_at,
                transfer: None,
                last_progress: 0,
                total,
            };
            item.show_controls();
            item
        }
    }

    fn start(&mut self, download: Download, path: PathBuf, data: *mut c_void) {
        let mut item = self.row(path.clone(), None, download.total, data);
        let replace = path.exists();
        let (send, result) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let bytes = Arc::new(AtomicU64::new(0));
        let worker = {
            let cancelled = Arc::clone(&cancelled);
            let bytes = Arc::clone(&bytes);
            thread::Builder::new()
                .name("hayate-download".into())
                .spawn(move || {
                    let result = download.save(&path, replace, &cancelled, |value| {
                        bytes.store(value, Ordering::Relaxed);
                    });
                    let _ = send.send(result);
                })
        };
        match worker {
            Ok(worker) => {
                item.transfer = Some(Transfer {
                    cancelled,
                    bytes,
                    result,
                    worker,
                })
            }
            Err(error) => item.status(&crate::ui_format!(
                "保存できません: {error}",
                "Could not save: {error}"
            )),
        }
        item.show_controls();
        self.items.push_front(item);
        if self.items.len() > MAX_RECENT
            && let Some(index) = self.items.iter().rposition(|item| item.transfer.is_none())
            && let Some(item) = self.items.remove(index)
        {
            unsafe { gtk_widget_destroy(item.row) };
        }
        self.show();
    }

    pub fn poll(&mut self, window: *mut Widget, library: &Library, data: *mut c_void) {
        // Let the response signal return before releasing the native dialog or
        // opening the downloads popover. Its backend may still be closing.
        if let Some(path) = self.response.take()
            && let Some((download, chooser)) = self.choosing.take()
        {
            unsafe { g_object_unref(chooser.cast()) };
            if let Some(path) = path {
                self.start(download, path, data);
            }
        }

        for item in &mut self.items {
            if item.poll() && self.history {
                item.save_history(library);
            }
        }
        self.choose(window, data);
    }

    fn cancel(&self, button: *mut Widget) {
        if let Some(item) = self.items.iter().find(|item| item.cancel == button)
            && let Some(transfer) = &item.transfer
        {
            transfer.cancelled.store(true, Ordering::Relaxed);
            unsafe { gtk_widget_set_sensitive(button, 0) };
        }
    }

    fn reveal(&self, button: *mut Widget) {
        let Some(item) = self
            .items
            .iter()
            .find(|item| item.reveal == button && item.completed_at.is_some())
        else {
            return;
        };
        if let Some(parent) = item.path.parent()
            && let Ok(uri) = url::Url::from_directory_path(parent)
            && unsafe {
                g_app_info_launch_default_for_uri(
                    ctext(uri.as_str()).as_ptr(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                )
            } != 0
        {
            return;
        }
        item.status(crate::ui!(
            "保存先フォルダーを開けませんでした。",
            "Could not open the destination folder."
        ));
    }

    fn forget(&mut self, button: *mut Widget, library: &Library) {
        let Some(index) = self
            .items
            .iter()
            .position(|item| item.forget == button && item.transfer.is_none())
        else {
            return;
        };
        if self.history
            && self.items[index].completed_at.is_some()
            && let Ok(url) = url::Url::from_file_path(&self.items[index].path)
            && let Err(error) = library.forget_download(url.as_str())
        {
            self.items[index].status(&crate::ui_format!(
                "履歴を消去できません: {error}",
                "Could not clear history: {error}"
            ));
            return;
        }
        let item = self.items.remove(index).unwrap();
        unsafe { gtk_widget_destroy(item.row) };
        if item.completed_at.is_some() {
            self.remove_history_rows(|other| other.path == item.path);
        }
        self.update_notice();
    }

    fn remove_history_rows(&mut self, matches: impl Fn(&Item) -> bool) {
        self.items.retain(|item| {
            if item.completed_at.is_some() && matches(item) {
                unsafe { gtk_widget_destroy(item.row) };
                false
            } else {
                true
            }
        });
    }

    fn update_notice(&self) {
        if !self.notice.is_null() && self.items.is_empty() {
            unsafe {
                gtk_label_set_text(
                    self.notice,
                    crate::ui!(c"ダウンロードはまだありません", c"No downloads yet").as_ptr(),
                )
            };
        }
    }

    pub(super) fn clear_history_since(
        &mut self,
        library: &Library,
        cutoff: i64,
    ) -> rusqlite::Result<()> {
        library.clear_download_history_since(cutoff)?;
        self.remove_history_rows(|item| {
            cutoff == 0 || item.completed_at.is_some_and(|time| time >= cutoff)
        });
        self.update_notice();
        Ok(())
    }

    pub fn shutdown(&mut self, library: &Library) {
        if let Some((_, chooser)) = self.choosing.take() {
            unsafe {
                gtk_native_dialog_destroy(chooser);
                g_object_unref(chooser.cast());
            }
        }
        self.pending.clear();
        for item in &self.items {
            if let Some(transfer) = &item.transfer {
                transfer.cancelled.store(true, Ordering::Relaxed);
            }
        }
        for item in &mut self.items {
            if let Some(transfer) = item.transfer.take() {
                let _ = transfer.worker.join();
                if matches!(transfer.result.try_recv(), Ok(Ok(()))) {
                    item.completed_at = Some(time::OffsetDateTime::now_utc().unix_timestamp());
                    if self.history {
                        item.save_history(library);
                    }
                }
            }
        }
    }
}

impl Item {
    fn status(&self, text: &str) {
        unsafe {
            gtk_label_set_text(self.status, ctext(text).as_ptr());
            gtk_widget_set_tooltip_text(self.status, ctext(text).as_ptr());
        }
    }

    fn save_history(&self, library: &Library) {
        if !super::is_private()
            && let Some(completed_at) = self.completed_at
            && let Ok(url) = url::Url::from_file_path(&self.path)
            && let Err(error) = library.remember_download(url.as_str(), completed_at, MAX_RECENT)
        {
            crate::ui_eprintln!(
                "ダウンロード履歴を保存できません: {error}",
                "Could not save download history: {error}"
            );
        }
    }

    fn show_controls(&self) {
        unsafe {
            gtk_widget_set_visible(self.cancel, self.transfer.is_some().into());
            gtk_widget_set_visible(self.reveal, self.completed_at.is_some().into());
            gtk_widget_set_visible(self.forget, self.transfer.is_none().into());
        }
    }

    fn poll(&mut self) -> bool {
        let Some(transfer) = &self.transfer else {
            return false;
        };
        match transfer.result.try_recv() {
            Ok(result) => {
                let transfer = self.transfer.take().unwrap();
                let _ = transfer.worker.join();
                self.completed_at = result
                    .is_ok()
                    .then(|| time::OffsetDateTime::now_utc().unix_timestamp());
                let text = match result {
                    Ok(()) => crate::ui!("保存しました", "Saved").into(),
                    Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {
                        crate::ui!("中止しました", "Canceled").into()
                    }
                    Err(error) => {
                        crate::ui_format!("保存できません: {error}", "Could not save: {error}")
                    }
                };
                self.status(&text);
                self.show_controls();
                return self.completed_at.is_some();
            }
            Err(TryRecvError::Empty) => {
                let bytes = transfer.bytes.load(Ordering::Relaxed);
                if bytes != self.last_progress {
                    self.last_progress = bytes;
                    let text = if let Some(total) = self.total.filter(|&size| size > 0) {
                        crate::ui_format!(
                            "保存中… {}%",
                            "Saving… {}%",
                            (bytes.saturating_mul(100) / total).min(100)
                        )
                    } else {
                        crate::ui_format!("保存中… {} KiB", "Saving… {} KiB", bytes / 1024)
                    };
                    self.status(&text);
                }
            }
            Err(TryRecvError::Disconnected) => {
                let _ = self.transfer.take().unwrap().worker.join();
                self.status(crate::ui!(
                    "ダウンロードが終了しました",
                    "Download finished"
                ));
                self.show_controls();
            }
        }
        false
    }
}

pub(super) fn selected_path(dialog: *mut Widget) -> Option<PathBuf> {
    unsafe {
        let file = gtk_file_chooser_get_file(dialog);
        if file.is_null() {
            return None;
        }
        let raw = g_file_get_path(file);
        g_object_unref(file.cast());
        if raw.is_null() {
            return None;
        }
        let text = CStr::from_ptr(raw);
        #[cfg(unix)]
        let path = {
            use std::os::unix::ffi::OsStrExt;
            PathBuf::from(std::ffi::OsStr::from_bytes(text.to_bytes()))
        };
        #[cfg(windows)]
        let path = PathBuf::from(text.to_string_lossy().as_ref());
        g_free(raw.cast());
        Some(path)
    }
}

extern "C" fn open(_button: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        state.toggle_downloads();
        0
    });
}

extern "C" fn choose_response(dialog: *mut Widget, response: c_int, data: *mut c_void) {
    callback(data, |state| {
        state.downloads.response(dialog, response);
        0
    });
}

extern "C" fn cancel_item(button: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        state.downloads.cancel(button);
        0
    });
}

extern "C" fn reveal_item(button: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        state.downloads.reveal(button);
        0
    });
}

extern "C" fn forget_item(button: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        state.downloads.forget(button, &state.library);
        0
    });
}
