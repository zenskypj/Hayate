//! User-selected files are read by the desktop process. Only bounded bytes and
//! basenames cross into the page sandbox; it never receives a filesystem path.

use std::{
    ffi::{CStr, c_void},
    io::Read,
    path::PathBuf,
};

use super::{Command, Tab, connect, ctext, gtk::*, session::FilePicker};
use crate::html::forms::{MAX_FILE_BYTES, MAX_SELECTED_BYTES, MAX_SELECTED_FILES, SelectedFile};

struct Selection {
    commands: super::engine::CommandSender,
    id: crate::html::NodeId,
    version: u64,
}

pub(super) fn open(tab: &Tab, request: FilePicker) {
    unsafe {
        let dialog = gtk_file_chooser_native_new(
            crate::ui!(c"添付するファイルを選択", c"Choose files to attach").as_ptr(),
            gtk_widget_get_toplevel(tab.canvas),
            0,
            crate::ui!(c"選択", c"Select").as_ptr(),
            crate::ui!(c"キャンセル", c"Cancel").as_ptr(),
        );
        gtk_file_chooser_set_select_multiple(dialog, request.multiple.into());
        gtk_file_chooser_set_local_only(dialog, 1);
        if !request.accept.trim().is_empty() {
            let filter = gtk_file_filter_new();
            gtk_file_filter_set_name(
                filter,
                crate::ui!(c"指定されたファイルの種類", c"Requested file types").as_ptr(),
            );
            for kind in request.accept.split(',').map(str::trim).take(64) {
                if kind.starts_with('.')
                    && kind.len() < 80
                    && !kind.contains(['/', '\\', '*', '?', '['])
                {
                    gtk_file_filter_add_pattern(filter, ctext(&format!("*{kind}")).as_ptr());
                } else if kind.contains('/') && kind.is_ascii() && kind.len() < 120 {
                    gtk_file_filter_add_mime_type(filter, ctext(kind).as_ptr());
                }
            }
            gtk_file_chooser_add_filter(dialog, filter);
            let all = gtk_file_filter_new();
            gtk_file_filter_set_name(all, crate::ui!(c"すべてのファイル", c"All files").as_ptr());
            gtk_file_filter_add_pattern(all, c"*".as_ptr());
            gtk_file_chooser_add_filter(dialog, all);
        }
        let data = Box::new(Selection {
            commands: tab.commands.sender(),
            id: request.id,
            version: tab.version,
        });
        connect(
            dialog,
            c"response",
            response as *const c_void,
            Box::into_raw(data).cast(),
        );
        gtk_native_dialog_show(dialog);
    }
}

extern "C" fn response(dialog: *mut Widget, response: i32, data: *mut c_void) {
    unsafe {
        let selection = *Box::from_raw(data.cast::<Selection>());
        let paths = (response == -3).then(|| selected_paths(dialog));
        gtk_native_dialog_destroy(dialog);
        g_object_unref(dialog.cast());
        let Some(paths) = paths else {
            let _ = selection.commands.send(Command::SelectFiles {
                id: selection.id,
                version: selection.version,
                files: None,
                error: None,
            });
            return;
        };
        let failed = selection.commands.clone();
        let id = selection.id;
        let version = selection.version;
        if std::thread::Builder::new()
            .name("hayate-file-selection".into())
            .spawn(move || {
                let result = paths.and_then(read_files);
                let (files, error) = match result {
                    Ok(files) => (Some(files), None),
                    Err(error) => (None, Some(error)),
                };
                let _ = selection.commands.send(Command::SelectFiles {
                    id,
                    version,
                    files,
                    error,
                });
            })
            .is_err()
        {
            let _ = failed.send(Command::SelectFiles {
                id,
                version,
                files: None,
                error: Some(
                    crate::ui!(
                        "ファイルの読み込みを開始できません。",
                        "Could not start reading files."
                    )
                    .into(),
                ),
            });
        }
    }
}

unsafe fn selected_paths(dialog: *mut Widget) -> Result<Vec<PathBuf>, String> {
    unsafe {
        let list = gtk_file_chooser_get_files(dialog);
        let mut item = list;
        let mut paths = Vec::new();
        let mut invalid = false;
        while !item.is_null() {
            let file = (*item).data.cast();
            let raw = g_file_get_path(file);
            g_object_unref(file.cast());
            if raw.is_null() {
                invalid = true;
            } else {
                let text = CStr::from_ptr(raw);
                #[cfg(unix)]
                let path = {
                    use std::os::unix::ffi::OsStrExt;
                    PathBuf::from(std::ffi::OsStr::from_bytes(text.to_bytes()))
                };
                #[cfg(windows)]
                let path = PathBuf::from(text.to_string_lossy().as_ref());
                if paths.len() < MAX_SELECTED_FILES {
                    paths.push(path);
                } else {
                    invalid = true;
                }
                g_free(raw.cast());
            }
            item = (*item).next;
        }
        g_slist_free(list);
        if invalid {
            Err(crate::ui!(
                "ローカルのファイルを64個以内で選択してください。",
                "Choose up to 64 local files."
            )
            .into())
        } else {
            Ok(paths)
        }
    }
}

fn read_files(paths: Vec<PathBuf>) -> Result<Vec<SelectedFile>, String> {
    if paths.len() > MAX_SELECTED_FILES {
        return Err(
            crate::ui!("選択するファイルが多すぎます。", "Too many files selected.").into(),
        );
    }
    let mut total = 0usize;
    let mut files = Vec::new();
    for path in paths {
        let mut options = std::fs::OpenOptions::new();
        options.read(true);
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NONBLOCK);
        }
        let file = options.open(&path).map_err(|_| {
            crate::ui!(
                "選択したファイルを開けません。",
                "Could not open the selected file."
            )
        })?;
        let metadata = file.metadata().map_err(|_| {
            crate::ui!(
                "ファイル情報を取得できません。",
                "Could not get file information."
            )
        })?;
        if !metadata.is_file() {
            return Err(crate::ui!(
                "通常のファイルだけを添付できます。",
                "Only regular files can be attached."
            )
            .into());
        }
        if metadata.len() > MAX_FILE_BYTES as u64 {
            return Err(crate::ui!(
                "添付は1ファイル8 MiBまでです。",
                "Each attachment must be 8 MiB or less."
            )
            .into());
        }
        let limit = MAX_FILE_BYTES.min(MAX_SELECTED_BYTES.saturating_sub(total));
        let mut bytes = Vec::new();
        file.take(limit as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| crate::ui!("ファイルを読み込めません。", "Could not read file."))?;
        if bytes.len() > limit {
            return Err(crate::ui!(
                "添付は1ファイル8 MiB、合計16 MiBまでです。",
                "Attachments are limited to 8 MiB each and 16 MiB total."
            )
            .into());
        }
        total += bytes.len();
        let name = path
            .file_name()
            .ok_or(crate::ui!(
                "ファイル名を取得できません。",
                "Could not get file name."
            ))?
            .to_string_lossy()
            .replace(['/', '\\', '\r', '\n', '\0'], "_");
        let mime = match path
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str()
        {
            "txt" => "text/plain",
            "html" | "htm" => "text/html",
            "json" => "application/json",
            "csv" => "text/csv",
            "pdf" => "application/pdf",
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "gif" => "image/gif",
            "webp" => "image/webp",
            "svg" => "image/svg+xml",
            "zip" => "application/zip",
            _ => "application/octet-stream",
        }
        .to_owned();
        let modified = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |time| time.as_millis().min(u64::MAX as u128) as u64);
        files.push(SelectedFile {
            name,
            mime,
            modified,
            bytes: bytes.into(),
        });
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_only_regular_bounded_files_and_exposes_basename() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("attachment.txt");
        std::fs::write(&path, "selected content").unwrap();
        let files = read_files(vec![path.clone()]).unwrap();
        assert_eq!(files[0].name, "attachment.txt");
        assert_eq!(&*files[0].bytes, b"selected content");
        assert!(
            !serde_json::to_string(&files)
                .unwrap()
                .contains(directory.path().to_str().unwrap())
        );
        assert!(read_files(vec![directory.path().to_owned()]).is_err());
        std::fs::File::create(&path)
            .unwrap()
            .set_len(MAX_FILE_BYTES as u64 + 1)
            .unwrap();
        assert!(read_files(vec![path]).is_err());
        assert!(read_files(Vec::new()).unwrap().is_empty());
    }
}
