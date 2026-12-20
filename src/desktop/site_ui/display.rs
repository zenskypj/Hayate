//! Only the browser process enumerates monitors. No screen identifiers or
//! coordinates are accepted from the page.
use super::*;

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Monitor {
    pub label: String,
    #[cfg(target_os = "linux")]
    pub input: String,
    #[cfg(target_os = "linux")]
    pub size: String,
}

#[cfg(target_os = "linux")]
pub(super) fn available(window: *mut Widget) -> Result<Vec<Monitor>, &'static str> {
    use std::os::unix::fs::PermissionsExt;
    if !std::fs::metadata("/usr/bin/ffmpeg")
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    {
        return Err(crate::ui!("FFmpeg が見つかりません。", "FFmpeg not found."));
    }
    let display = unsafe { gtk_widget_get_display(window) };
    let name = unsafe { std::ffi::CStr::from_ptr(gdk_display_get_name(display)) }.to_string_lossy();
    if std::env::var_os("WAYLAND_DISPLAY").is_some()
        || !name.starts_with(':')
        || !name[1..].bytes().all(|c| c.is_ascii_digit() || c == b'.')
    {
        return Err(crate::ui!(
            "ローカルの X11 セッションが必要です。Wayland は未対応です。",
            "A local X11 session is required. Wayland is unsupported."
        ));
    }
    let mut screens = Vec::new();
    for index in 0..unsafe { gdk_display_get_n_monitors(display) } {
        let monitor = unsafe { gdk_display_get_monitor(display, index) };
        if monitor.is_null() {
            continue;
        }
        let mut rect = GdkRectangle {
            x: 0,
            y: 0,
            width: 0,
            height: 0,
        };
        unsafe { gdk_monitor_get_geometry(monitor, &mut rect) };
        let scale = unsafe { gdk_monitor_get_scale_factor(monitor) };
        if rect.x < 0 || rect.y < 0 || rect.width <= 0 || rect.height <= 0 || scale <= 0 {
            continue;
        }
        let size = format!("{}x{}", rect.width * scale, rect.height * scale);
        screens.push(Monitor {
            label: crate::ui_format!(
                "画面 {}（{}）を共有",
                "Share screen {} ({})",
                index + 1,
                size
            ),
            input: format!("{name}+{},{}", rect.x * scale, rect.y * scale),
            size,
        });
    }
    if screens.is_empty() {
        return Err(crate::ui!(
            "共有可能な画面がありません。",
            "No screens available to share."
        ));
    }
    Ok(screens)
}

#[cfg(windows)]
pub(super) fn available(_: *mut Widget) -> Result<Vec<Monitor>, &'static str> {
    if !std::env::current_exe()
        .is_ok_and(|exe| exe.with_file_name("hayate-media-capture.exe").is_file())
    {
        return Err(crate::ui!(
            "共有ヘルパーが見つかりません。",
            "Sharing helper not found."
        ));
    }
    Ok(vec![Monitor {
        label: crate::ui!("メイン画面を共有", "Share main screen").into(),
    }])
}

impl State {
    pub(super) fn request_display(&mut self, target: Target, request: Request) {
        if !self.modules.screen_share
            || !self.current_permission_tab(&target)
            || self.site_permissions.prompt.is_some()
            || self.site_permissions.display.is_some()
        {
            self.permission_reply(&target, request.id, Outcome::Denied);
            return;
        }
        let Ok(monitors) = available(self.window) else {
            self.permission_reply(&target, request.id, Outcome::DeviceNotFound);
            return;
        };
        unsafe {
            let shell = super::super::modal::Dialog::new(
                self.window,
                crate::ui!(c"画面共有", c"Screen sharing"),
            );
            let dialog = shell.widget;
            gtk_window_set_default_size(
                dialog,
                super::super::dpi::px(510),
                super::super::dpi::px(245),
            );
            gtk_widget_set_margin_start(shell.content, 18);
            gtk_widget_set_margin_end(shell.content, 18);
            let text = crate::ui_format!(
                "共有先　{}\n\n選んだ画面全体がこのサイトに送られます。\n通知、パスワード、他のアプリも映ります。\n音声は共有しません。タブを切り替えると終了します。",
                "Share with {}\n\nThis site will receive the entire selected screen.\nNotifications, passwords and other apps will be visible.\nNo audio. Switching tabs ends sharing.",
                target.origin
            );
            let question = gtk_label_new(ctext(&text).as_ptr());
            gtk_label_set_xalign(question, 0.);
            gtk_label_set_line_wrap(question, 1);
            gtk_label_set_line_wrap_mode(question, 2);
            gtk_box_pack_start(shell.content, question, 0, 0, 12);
            shell.button(crate::ui!(c"キャンセル", c"Cancel"), -6);
            for (i, monitor) in monitors.iter().enumerate() {
                shell.button(&ctext(&monitor.label), i as i32 + 1);
            }
            shell.default(-6);
            shell.on_response(respond, self.callbacks);
            self.site_permissions.prompt = Some(Prompt {
                target,
                request,
                dialog,
                monitors,
            });
            gtk_widget_show_all(dialog);
        }
    }

    pub(super) fn approve_display(&mut self, prompt: Prompt, response: i32) {
        let id = prompt.request.id;
        let target = prompt.target;
        let selected = usize::try_from(response)
            .ok()
            .and_then(|n| n.checked_sub(1))
            .and_then(|i| prompt.monitors.get(i));
        if let Some(monitor) = selected
            && self.modules.screen_share
            && self.site_permissions.display.is_none()
            && available(self.window).is_ok_and(|list| list.contains(monitor))
        {
            if let Ok(capture) = capture::Capture::screen(id, monitor.clone()) {
                self.site_permissions.display = Some((target, capture));
                unsafe {
                    gtk_widget_set_visible(self.site_permissions.display_button, 1);
                }
                return;
            }
            self.permission_reply(&target, id, Outcome::DeviceBusy);
        } else {
            self.permission_reply(&target, id, Outcome::Denied);
        }
    }
}
