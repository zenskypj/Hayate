//! Keep the native prompt owner alive and dispatch GTK events during device verification.
use super::Result;
use crate::desktop::{gtk::*, modal};
use std::{ffi::c_void, thread};

struct Pending<T> {
    dialog: *mut Widget,
    worker: thread::JoinHandle<Result<T>>,
}

extern "C" fn poll<T>(data: *mut c_void) -> i32 {
    // The timeout is removed on the GTK thread before Pending leaves scope.
    let pending = unsafe { &*data.cast::<Pending<T>>() };
    if pending.worker.is_finished() {
        unsafe { modal::respond(pending.dialog, 1) };
    }
    1
}

pub(super) fn run<T, Work>(
    parent: *mut Widget,
    prepare: impl FnOnce(*mut Widget) -> Result<Work>,
    cancel_request: impl FnOnce(),
) -> Result<T>
where
    T: Send + 'static,
    Work: FnOnce() -> Result<T> + Send + 'static,
{
    let dialog = modal::Dialog::new(parent, c"Windows Hello");
    let cancel = dialog.button(crate::ui!(c"キャンセル", c"Cancel"), 0);
    let message = unsafe {
        let label = gtk_label_new(
            crate::ui!(
                c"Windows Hello で本人確認してください。",
                c"Verify your identity with Windows Hello."
            )
            .as_ptr(),
        );
        gtk_box_pack_start(dialog.content, label, 0, 0, 12);
        gtk_widget_show_all(dialog.widget);
        label
    };
    let result = (|| {
        // Resolve the native handle on the GTK thread before starting the worker.
        let work = prepare(dialog.widget)?;
        let worker = thread::Builder::new()
            .name("windows-hello".into())
            .spawn(work)
            .map_err(|_| {
                crate::ui!(
                    "Windows Hello の処理を開始できませんでした。",
                    "Could not start Windows Hello."
                )
            })?;
        let mut pending = Pending {
            dialog: dialog.widget,
            worker,
        };
        let source = unsafe { g_timeout_add(40, poll::<T>, (&raw mut pending).cast()) };
        let cancelled = dialog.run() != 1;
        if cancelled {
            unsafe {
                gtk_widget_set_sensitive(cancel, 0);
                gtk_label_set_text(
                    message,
                    crate::ui!(c"認証をキャンセルしています…", c"Canceling authentication…")
                        .as_ptr(),
                );
            }
            cancel_request();
            // Never accept a late success after Cancel, even if the OS completed concurrently.
            while !pending.worker.is_finished() {
                dialog.run();
            }
        }
        unsafe { g_source_remove(source) };
        let output = pending.worker.join().map_err(|_| {
            crate::ui!(
                "Windows Hello の処理を終了しました。",
                "Windows Hello finished."
            )
        })?;
        if cancelled {
            Err(crate::ui!(
                "Windows Hello の認証をキャンセルしました。",
                "Windows Hello canceled."
            )
            .into())
        } else {
            output
        }
    })();
    unsafe { gtk_widget_destroy(dialog.widget) };
    result
}

#[test]
#[ignore = "requires an isolated GTK display"]
fn device_prompt_dispatches_cancel_and_rejects_late_success() {
    use std::{ptr, sync::mpsc, time::Duration};
    extern "C" fn cancel(data: *mut c_void) -> i32 {
        unsafe { modal::respond(data.cast(), 0) };
        0
    }
    unsafe {
        assert_ne!(gtk_init_check(ptr::null_mut(), ptr::null_mut()), 0);
        let parent = gtk_window_new(TOPLEVEL);
        gtk_widget_show_all(parent);
        let (send, receive) = mpsc::channel();
        let result = run(
            parent,
            |dialog| {
                g_timeout_add(10, cancel, dialog.cast());
                Ok(move || {
                    receive
                        .recv_timeout(Duration::from_secs(3))
                        .map_err(|_| "timeout".to_owned())?;
                    Ok(42)
                })
            },
            || send.send(()).unwrap(),
        );
        assert!(result.unwrap_err().contains("キャンセル"));
        assert_eq!(run(parent, |_| Ok(|| Ok(42)), || panic!()).unwrap(), 42);
        gtk_widget_destroy(parent);
    }
}
