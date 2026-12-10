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

use super::{Icon, callback, connect, ctext, gtk::*, style_class};

const MAX_ACTIVE: usize = 6;
const MAX_RECENT: usize = 20;
const SAVE: c_int = 1;
const ACCEPT: c_int = -3;

pub(super) struct Downloads {
    button: *mut Widget,
    pub(super) panel: *mut Widget,
    list: *mut Widget,
    notice: *mut Widget,
    items: VecDeque<Item>,
    pending: VecDeque<Download>,
    choosing: Option<(Download, *mut Widget)>,
    response: Option<Option<PathBuf>>,
}

struct Item {
    row: *mut Widget,
    status: *mut Widget,
    cancel: *mut Widget,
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

    pub unsafe fn new(toolbar: *mut Widget) -> Self {
        unsafe {
            let button = Icon::Download.button(c"ダウンロード (Ctrl+J)");
            style_class(button, c"hayate-tool-button");
            gtk_box_pack_start(toolbar, button, 0, 0, 0);

            let panel = gtk_popover_new(button);
            gtk_popover_set_modal(panel, 0);
            gtk_widget_set_name(panel, c"hayate-downloads".as_ptr());
            let content = gtk_box_new(BOX_VERTICAL, 6);
            let notice = gtk_label_new(c"ダウンロードはまだありません".as_ptr());
            gtk_box_pack_start(content, notice, 0, 0, 0);
            let scroll = gtk_scrolled_window_new(ptr::null_mut(), ptr::null_mut());
            gtk_widget_set_size_request(scroll, 350, 210);
            gtk_scrolled_window_set_policy(scroll, POLICY_NEVER, POLICY_AUTOMATIC);
            let list = gtk_box_new(BOX_VERTICAL, 4);
            gtk_container_add(scroll, list);
            gtk_box_pack_start(content, scroll, 1, 1, 0);
            gtk_container_add(panel, content);
            Self {
                button,
                panel,
                list,
                notice,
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
        unsafe {
            gtk_widget_show_all(self.panel);
            for item in &self.items {
                gtk_widget_set_visible(item.cancel, item.transfer.is_some().into());
            }
            gtk_popover_popup(self.panel);
        }
    }

    pub fn popdown(&self) {
        unsafe { gtk_popover_popdown(self.panel) }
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
                gtk_label_set_text(self.notice, c"同時ダウンロードの上限に達しました".as_ptr())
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
                    c"ファイルを保存 — プライベートウィンドウを閉じても保存したファイルは残ります"
                        .as_ptr()
                } else {
                    c"ファイルを保存".as_ptr()
                },
                parent,
                SAVE,
                c"保存".as_ptr(),
                c"キャンセル".as_ptr(),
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

    fn start(&mut self, download: Download, path: PathBuf, data: *mut c_void) {
        let mut item = unsafe {
            let row = gtk_box_new(BOX_HORIZONTAL, 3);
            let lines = gtk_box_new(BOX_VERTICAL, 2);
            let name = gtk_label_new(
                ctext(&path.file_name().unwrap_or_default().to_string_lossy()).as_ptr(),
            );
            let status = gtk_label_new(c"保存中…".as_ptr());
            let cancel = gtk_button_new_with_label(c"中止".as_ptr());
            gtk_label_set_xalign(name, 0.0);
            gtk_label_set_xalign(status, 0.0);
            gtk_label_set_ellipsize(name, 3);
            gtk_label_set_ellipsize(status, 3);
            gtk_label_set_max_width_chars(name, 34);
            gtk_label_set_max_width_chars(status, 34);
            gtk_box_pack_start(lines, name, 0, 0, 0);
            gtk_box_pack_start(lines, status, 0, 0, 0);
            gtk_box_pack_start(row, lines, 1, 1, 0);
            gtk_box_pack_start(row, cancel, 0, 0, 0);
            gtk_box_pack_start(self.list, row, 0, 0, 0);
            gtk_box_reorder_child(self.list, row, 0);
            gtk_widget_set_tooltip_text(name, ctext(&path.to_string_lossy()).as_ptr());
            connect(cancel, c"clicked", cancel_item as *const c_void, data);
            gtk_widget_show_all(row);
            gtk_label_set_text(self.notice, c"ダウンロード".as_ptr());
            Item {
                row,
                status,
                cancel,
                transfer: None,
                last_progress: 0,
                total: download.total,
            }
        };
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
            Err(error) => item.status(&format!("保存できません: {error}")),
        }
        if item.transfer.is_none() {
            unsafe { gtk_widget_set_visible(item.cancel, 0) };
        }
        self.items.push_front(item);
        if self.items.len() > MAX_RECENT
            && let Some(index) = self.items.iter().rposition(|item| item.transfer.is_none())
            && let Some(item) = self.items.remove(index)
        {
            unsafe { gtk_widget_destroy(item.row) };
        }
        self.show();
    }

    pub fn poll(&mut self, window: *mut Widget, data: *mut c_void) {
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
            item.poll();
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

    pub fn shutdown(&mut self) {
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

    fn poll(&mut self) {
        let Some(transfer) = &self.transfer else {
            return;
        };
        match transfer.result.try_recv() {
            Ok(result) => {
                let transfer = self.transfer.take().unwrap();
                let _ = transfer.worker.join();
                let text = match result {
                    Ok(()) => "保存しました".into(),
                    Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {
                        "中止しました".into()
                    }
                    Err(error) => format!("保存できません: {error}"),
                };
                self.status(&text);
                unsafe { gtk_widget_set_visible(self.cancel, 0) };
            }
            Err(TryRecvError::Empty) => {
                let bytes = transfer.bytes.load(Ordering::Relaxed);
                if bytes != self.last_progress {
                    self.last_progress = bytes;
                    let text = if let Some(total) = self.total.filter(|&size| size > 0) {
                        format!("保存中… {}%", (bytes.saturating_mul(100) / total).min(100))
                    } else {
                        format!("保存中… {} KiB", bytes / 1024)
                    };
                    self.status(&text);
                }
            }
            Err(TryRecvError::Disconnected) => {
                let _ = self.transfer.take().unwrap().worker.join();
                self.status("ダウンロードが終了しました");
                unsafe { gtk_widget_set_visible(self.cancel, 0) };
            }
        }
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
