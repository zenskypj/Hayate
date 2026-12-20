mod releases;

use std::{
    ffi::{c_int, c_void},
    io,
    path::PathBuf,
    sync::mpsc::{self, Receiver, TryRecvError},
    time::{Duration, Instant},
};

use self::releases::{Distribution, Outcome, Update};
use super::{State, callback, ctext, gtk::*, modal};

const CHECK: c_int = 1;
const DOWNLOAD: c_int = 2;

pub(super) struct Updates {
    profile: Option<PathBuf>,
    distribution: Option<Distribution>,
    next_check: Instant,
    job: Option<Receiver<io::Result<Outcome>>>,
    status: String,
    update: Option<Update>,
    dialog: Option<Dialog>,
}

struct Dialog {
    widget: *mut Widget,
    status: *mut Widget,
    check: *mut Widget,
    download: *mut Widget,
}

impl Drop for Dialog {
    fn drop(&mut self) {
        unsafe { gtk_widget_destroy(self.widget) };
    }
}

impl Updates {
    pub(super) fn new(profile: Option<PathBuf>) -> Self {
        let distribution = Distribution::current();
        Self {
            profile,
            distribution,
            next_check: Instant::now() + Duration::from_secs(3),
            job: None,
            status: if distribution.is_some() {
                crate::ui!("更新を確認できます。", "You can check for updates.")
            } else {
                crate::ui!(
                    "この実行環境の配布形式を確認できません。",
                    "Could not identify the package format."
                )
            }
            .into(),
            update: None,
            dialog: None,
        }
    }

    fn start(&mut self, manual: bool) {
        let Some(distribution) = self.distribution else {
            return;
        };
        if self.job.is_some() {
            return;
        }
        let profile = self.profile.clone();
        let (sender, receiver) = mpsc::channel();
        match std::thread::Builder::new()
            .name("hayate-release-check".into())
            .spawn(move || {
                let _ = sender.send(releases::check(profile.as_deref(), distribution, manual));
            }) {
            Ok(_) => {
                self.job = Some(receiver);
                if manual {
                    self.status = crate::ui!(
                        "GitHub で更新を確認しています…",
                        "Checking GitHub for updates…"
                    )
                    .into();
                }
            }
            Err(error) => self.set_error(error),
        }
        self.refresh();
    }

    pub(super) fn poll(
        &mut self,
        parent: *mut Widget,
        callbacks: *mut c_void,
        automatic: bool,
        notifications: bool,
    ) {
        if let Some(job) = &self.job {
            let result = match job.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => {
                    Some(Err(io::Error::other("Release check stopped")))
                }
            };
            if let Some(result) = result {
                self.job = None;
                match result {
                    Ok(Outcome::Skipped(wait)) => self.next_check = Instant::now() + wait,
                    Ok(Outcome::Busy) => {
                        self.status = crate::ui!(
                            "別のウィンドウで更新を確認中です。",
                            "Another window is checking for updates."
                        )
                        .into()
                    }
                    Ok(Outcome::Checked { update, notify }) => {
                        self.next_check = Instant::now() + releases::DAILY_INTERVAL;
                        self.status = match &update {
                            Some(update) => crate::ui_format!(
                                "Hayate {} を入手できます。\n{}",
                                "Hayate {} is available.\n{}",
                                update.version,
                                update.filename
                            ),
                            None => crate::ui!(
                                "現在の配布形式に対応する新しい版はありません。",
                                "No newer version for this package format."
                            )
                            .into(),
                        };
                        self.update = update;
                        if notifications && notify && self.dialog.is_none() {
                            self.show(parent, callbacks);
                        }
                    }
                    Err(error) => self.set_error(error),
                }
                self.refresh();
            }
        }
        if automatic
            && self.profile.is_some()
            && self.distribution.is_some()
            && Instant::now() >= self.next_check
        {
            self.next_check = Instant::now() + Duration::from_secs(60);
            self.start(false);
        }
    }

    fn set_error(&mut self, error: io::Error) {
        eprintln!("Hayate release check: {error}");
        self.status = crate::ui!(
            "更新を確認できませんでした。時間をおいて再試行してください。",
            "Update check failed. Try again later."
        )
        .into();
    }

    fn refresh(&self) {
        if let Some(dialog) = &self.dialog {
            unsafe {
                gtk_label_set_text(dialog.status, ctext(&self.status).as_ptr());
                gtk_widget_set_sensitive(
                    dialog.check,
                    (self.distribution.is_some() && self.job.is_none()).into(),
                );
                gtk_widget_set_sensitive(dialog.download, self.update.is_some().into());
            }
        }
    }

    fn show(&mut self, parent: *mut Widget, callbacks: *mut c_void) {
        if let Some(dialog) = &self.dialog {
            unsafe { gtk_window_present(dialog.widget) };
            return;
        }
        unsafe {
            let shell =
                modal::Dialog::new(parent, crate::ui!(c"ソフトウェア情報", c"About Hayate"));
            gtk_window_set_modal(shell.widget, 0);
            let distribution = self.distribution.map_or(
                crate::ui!("配布形式不明", "Unknown package format"),
                Distribution::label,
            );
            let build = format!("Hayate {}\n{distribution}", releases::VERSION);
            let heading = gtk_label_new(ctext(&build).as_ptr());
            gtk_label_set_xalign(heading, 0.0);
            gtk_box_pack_start(shell.content, heading, 0, 0, 6);
            let status = gtk_label_new(ctext(&self.status).as_ptr());
            gtk_label_set_line_wrap(status, 1);
            gtk_label_set_max_width_chars(status, 46);
            gtk_label_set_xalign(status, 0.0);
            gtk_box_pack_start(shell.content, status, 0, 0, 6);
            shell.button(crate::ui!(c"閉じる", c"Close"), -6);
            let check = shell.button(crate::ui!(c"更新を確認", c"Check for updates"), CHECK);
            let download = shell.button(crate::ui!(c"ダウンロード", c"Downloads"), DOWNLOAD);
            shell.on_response(response, callbacks);
            self.dialog = Some(Dialog {
                widget: shell.widget,
                status,
                check,
                download,
            });
            self.refresh();
            gtk_widget_show_all(shell.widget);
        }
    }
}

impl State {
    pub(super) fn show_software_info(&mut self) {
        self.dismiss_popovers();
        self.updates.show(self.window, self.callbacks);
    }
}

extern "C" fn response(_: *mut Widget, action: c_int, data: *mut c_void) {
    callback(data, |state| {
        match action {
            CHECK => state.updates.start(true),
            DOWNLOAD => {
                if let Some(update) = &state.updates.update {
                    let address = update.download.to_string();
                    state.updates.dialog.take();
                    state.create(address);
                }
            }
            _ => {
                state.updates.dialog.take();
            }
        }
        0
    });
}
