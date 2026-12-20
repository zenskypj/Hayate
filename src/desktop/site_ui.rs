//! Site permission controls and host-side authorization.

use std::{
    collections::HashMap,
    ffi::c_void,
    path::Path,
    ptr,
    time::{Duration, Instant},
};

use crate::browser::permissions::{
    Decision, Kind, Operation, Request, Result as Outcome, secure_origin,
};

use super::{
    Command, ConnectionSecurity, State, Tab, callback, connect, ctext, gtk::*, style_class,
};

#[cfg(any(target_os = "linux", windows))]
mod capture;
#[cfg(any(target_os = "linux", windows))]
mod display;

pub(super) fn display_requirements(window: *mut Widget) -> Result<(), String> {
    #[cfg(any(target_os = "linux", windows))]
    return display::available(window)
        .map(|_| ())
        .map_err(str::to_owned);
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = window;
        Err(crate::ui!("この OS は未対応です。", "Unsupported operating system.").into())
    }
}
#[cfg(target_os = "linux")]
mod location;

#[derive(Clone, Eq, PartialEq)]
pub(super) struct Target {
    pub tab: u64,
    pub version: u64,
    pub document: u64,
    pub origin: String,
}

impl Target {
    fn same_document(&self, other: &Self) -> bool {
        self.tab == other.tab && self.document == other.document && self.origin == other.origin
    }

    pub(super) fn for_tab(tab: &Tab) -> Option<Self> {
        if !tab.engine_online
            || tab.pending_destination
            || !matches!(
                tab.connection_security,
                ConnectionSecurity::Encrypted | ConnectionSecurity::Unencrypted
            )
        {
            return None;
        }
        let origin = secure_origin(&url::Url::parse(&tab.address).ok()?)?;
        Some(Self {
            tab: tab.id,
            version: tab.version,
            document: tab.permission_document,
            origin,
        })
    }
}

enum Book {
    Memory(HashMap<(String, Kind), Decision>),
    Disk(rusqlite::Connection),
    Unavailable,
}

impl Book {
    fn open(profile: Option<&Path>) -> Self {
        let Some(profile) = profile else {
            return Self::Memory(HashMap::new());
        };
        let result = (|| {
            std::fs::create_dir_all(profile).map_err(|error| error.to_string())?;
            let db = rusqlite::Connection::open(profile.join("site-permissions.sqlite3"))
                .map_err(|error| error.to_string())?;
            db.busy_timeout(Duration::from_millis(500))
                .map_err(|error| error.to_string())?;
            db.execute_batch(
                "CREATE TABLE IF NOT EXISTS site_permissions (
                origin TEXT NOT NULL, kind TEXT NOT NULL, decision INTEGER NOT NULL,
                PRIMARY KEY (origin, kind));",
            )
            .map_err(|error| error.to_string())?;
            Ok::<_, String>(db)
        })();
        match result {
            Ok(db) => Self::Disk(db),
            Err(error) => {
                eprintln!("Hayate site permissions: {error}");
                Self::Unavailable
            }
        }
    }

    fn decision(&self, origin: &str, kind: Kind) -> Decision {
        if !kind.supported() {
            return Decision::Block;
        }
        match self {
            Self::Unavailable => Decision::Block,
            Self::Memory(store) => store
                .get(&(origin.to_owned(), kind))
                .copied()
                .unwrap_or_default(),
            Self::Disk(db) => {
                use rusqlite::OptionalExtension;
                match db
                    .query_row(
                        "SELECT decision FROM site_permissions WHERE origin=?1 AND kind=?2",
                        (origin, kind.name()),
                        |row| row.get::<_, i32>(0),
                    )
                    .optional()
                {
                    Ok(Some(1)) => Decision::Allow,
                    Ok(None) => Decision::Ask,
                    _ => Decision::Block,
                }
            }
        }
    }

    fn set(&mut self, origin: &str, kind: Kind, decision: Decision) -> Result<(), String> {
        match self {
            Self::Unavailable => Err(crate::ui!(
                "権限設定を開けません。",
                "Could not open permission settings."
            )
            .into()),
            Self::Memory(store) => {
                if decision == Decision::Ask {
                    store.remove(&(origin.to_owned(), kind));
                } else {
                    store.insert((origin.to_owned(), kind), decision);
                }
                Ok(())
            }
            Self::Disk(db) => {
                let result = if decision == Decision::Ask {
                    db.execute(
                        "DELETE FROM site_permissions WHERE origin=?1 AND kind=?2",
                        (origin, kind.name()),
                    )
                } else {
                    db.execute(
                        "INSERT INTO site_permissions(origin,kind,decision) VALUES (?1,?2,?3)
                        ON CONFLICT(origin,kind) DO UPDATE SET decision=excluded.decision",
                        (
                            origin,
                            kind.name(),
                            if decision == Decision::Allow { 1 } else { 2 },
                        ),
                    )
                };
                result.map(|_| ()).map_err(|error| error.to_string())
            }
        }
    }
}

struct Row {
    kind: Kind,
    combo: *mut Widget,
    unavailable: *mut Widget,
}

#[derive(Default)]
struct TemporaryGrants(Vec<(Target, Kind)>);

impl TemporaryGrants {
    fn allows(&self, target: &Target, kind: Kind) -> bool {
        self.0
            .iter()
            .any(|(owner, allowed)| owner.same_document(target) && *allowed == kind)
    }

    fn allow(&mut self, target: &Target, kind: Kind) {
        if !self.allows(target, kind) {
            self.0.push((target.clone(), kind));
        }
    }

    fn revoke(&mut self, origin: &str, kind: Kind) {
        self.0
            .retain(|(target, allowed)| target.origin != origin || *allowed != kind);
    }
}

const RESPONSE_ALLOW_ONCE: i32 = 1;

struct Prompt {
    #[cfg(any(target_os = "linux", windows))]
    monitors: Vec<display::Monitor>,
    target: Target,
    request: Request,
    dialog: *mut Widget,
}

pub(super) struct Widgets {
    book: Book,
    temporary: TemporaryGrants,
    rows: Vec<Row>,
    panel_target: Option<Target>,
    capture_button: *mut Widget,
    #[cfg(any(target_os = "linux", windows))]
    capture: Option<(Target, capture::Capture)>,
    display_button: *mut Widget,
    #[cfg(any(target_os = "linux", windows))]
    display: Option<(Target, capture::Capture)>,
    prompt: Option<Prompt>,
    notice: *mut Widget,
    notice_title: *mut Widget,
    notice_body: *mut Widget,
    notice_expiry: Option<(Instant, Target)>,
    #[cfg(target_os = "linux")]
    location: Option<(Target, u64, location::Job)>,
}

fn label(kind: Kind) -> &'static std::ffi::CStr {
    match kind {
        Kind::Notifications => crate::ui!(c"通知", c"Notifications"),
        Kind::Location => crate::ui!(c"位置情報", c"Location"),
        Kind::Display => crate::ui!(c"画面共有", c"Screen sharing"),
        Kind::Camera => crate::ui!(c"カメラ", c"Camera"),
        Kind::Microphone => crate::ui!(c"マイク", c"Microphone"),
        Kind::ClipboardRead => crate::ui!(c"クリップボードの読み取り", c"Read clipboard"),
        Kind::ClipboardWrite => crate::ui!(c"クリップボードへの書き込み", c"Write to clipboard"),
    }
}

impl Widgets {
    pub(super) unsafe fn new(
        container: *mut Widget,
        anchor: *mut Widget,
        profile: Option<&Path>,
        capture_button: *mut Widget,
        display_button: *mut Widget,
    ) -> Self {
        unsafe {
            let title = gtk_label_new(crate::ui!(c"サイトの権限", c"Site permissions").as_ptr());
            gtk_widget_set_name(title, c"hayate-permissions-title".as_ptr());
            gtk_label_set_xalign(title, 0.0);
            gtk_box_pack_start(container, title, 0, 0, 4);
            let rows = Kind::ALL
                .into_iter()
                .map(|kind| {
                    let row = gtk_box_new(BOX_HORIZONTAL, 12);
                    let name = gtk_label_new(label(kind).as_ptr());
                    gtk_label_set_xalign(name, 0.0);
                    let combo = gtk_combo_box_text_new();
                    gtk_widget_set_tooltip_text(combo, label(kind).as_ptr());
                    atk_object_set_name(gtk_widget_get_accessible(combo), label(kind).as_ptr());
                    for option in [
                        crate::ui!(c"確認する", c"Ask"),
                        crate::ui!(c"許可", c"Allow"),
                        crate::ui!(c"ブロック", c"Block"),
                        crate::ui!(c"このページだけ許可", c"Allow on this page only"),
                    ] {
                        gtk_combo_box_text_append_text(combo, option.as_ptr());
                    }
                    let unavailable = gtk_label_new(crate::ui!(c"未対応", c"Unsupported").as_ptr());
                    style_class(unavailable, c"hayate-permission-unavailable");
                    gtk_box_pack_start(row, name, 1, 1, 0);
                    gtk_box_pack_start(row, combo, 0, 0, 0);
                    gtk_box_pack_start(row, unavailable, 0, 0, 0);
                    gtk_box_pack_start(container, row, 0, 0, 0);
                    Row {
                        kind,
                        combo,
                        unavailable,
                    }
                })
                .collect();

            let notice = gtk_popover_new(anchor);
            gtk_widget_set_name(notice, c"hayate-site-notice".as_ptr());
            gtk_popover_set_modal(notice, 0);
            let box_ = gtk_box_new(BOX_VERTICAL, 6);
            let notice_title = gtk_label_new(c"".as_ptr());
            gtk_widget_set_name(notice_title, c"hayate-permissions-title".as_ptr());
            let notice_body = gtk_label_new(c"".as_ptr());
            for widget in [notice_title, notice_body] {
                gtk_label_set_xalign(widget, 0.0);
                gtk_label_set_line_wrap(widget, 1);
                gtk_label_set_max_width_chars(widget, 54);
                gtk_box_pack_start(box_, widget, 0, 0, 0);
            }
            gtk_container_add(notice, box_);
            gtk_widget_show_all(box_);
            Self {
                book: Book::open(profile),
                temporary: TemporaryGrants::default(),
                rows,
                panel_target: None,
                capture_button,
                #[cfg(any(target_os = "linux", windows))]
                capture: None,
                display_button,
                #[cfg(any(target_os = "linux", windows))]
                display: None,
                prompt: None,
                notice,
                notice_title,
                notice_body,
                notice_expiry: None,
                #[cfg(target_os = "linux")]
                location: None,
            }
        }
    }

    pub(super) fn hide_capture_indicator(&self) {
        unsafe {
            gtk_widget_set_visible(self.capture_button, 0);
        }
    }

    pub(super) unsafe fn connect(&self, data: *mut c_void) {
        unsafe {
            connect(
                self.display_button,
                c"clicked",
                stop_display as *const c_void,
                data,
            );
            connect(
                self.capture_button,
                c"clicked",
                stop_capture as *const c_void,
                data,
            );
        }
        for row in &self.rows {
            unsafe { connect(row.combo, c"changed", changed as *const c_void, data) };
        }
    }

    pub(super) fn show(&mut self, target: Option<Target>) {
        self.panel_target = target;
        unsafe {
            for row in &self.rows {
                let supported = row.kind.supported();
                gtk_widget_set_visible(row.combo, supported.into());
                gtk_widget_set_visible(row.unavailable, (!supported).into());
                if supported {
                    let index = self.panel_target.as_ref().map_or(2, |target| {
                        if self.temporary.allows(target, row.kind)
                            && self.book.decision(&target.origin, row.kind) == Decision::Ask
                        {
                            3
                        } else {
                            decision_index(self.decision(target, row.kind))
                        }
                    });
                    gtk_combo_box_set_active(row.combo, index);
                    gtk_widget_set_sensitive(row.combo, self.panel_target.is_some().into());
                }
            }
        }
    }

    fn decision(&self, target: &Target, kind: Kind) -> Decision {
        let saved = self.book.decision(&target.origin, kind);
        if saved == Decision::Ask && self.temporary.allows(target, kind) {
            Decision::Allow
        } else {
            saved
        }
    }

    fn decisions(&self, target: &Target) -> Vec<(Kind, Decision)> {
        Kind::ALL
            .into_iter()
            .map(|kind| (kind, self.decision(target, kind)))
            .collect()
    }

    fn set_decision(
        &mut self,
        target: &Target,
        kind: Kind,
        decision: Decision,
        once: bool,
    ) -> Result<(), String> {
        self.book.set(&target.origin, kind, decision)?;
        self.temporary.revoke(&target.origin, kind);
        if once {
            self.temporary.allow(target, kind);
        }
        Ok(())
    }

    pub(super) fn forget_tab(&mut self, tab: u64) {
        self.temporary.0.retain(|(target, _)| target.tab != tab);
    }

    pub(super) fn can_move_tab(&self, tab: u64) -> bool {
        #[cfg(any(target_os = "linux", windows))]
        if self
            .display
            .as_ref()
            .is_some_and(|(owner, _)| owner.tab == tab)
        {
            return false;
        }
        self.prompt
            .as_ref()
            .is_none_or(|prompt| prompt.target.tab != tab)
    }

    pub(super) fn move_tab(&mut self, tab: u64, destination: &mut Self) {
        if let (Book::Memory(source), Book::Memory(target)) = (&self.book, &mut destination.book) {
            target.clone_from(source);
        }
        self.temporary.0.retain(|(target, kind)| {
            if target.tab != tab {
                return true;
            }
            destination.temporary.allow(target, *kind);
            false
        });
        #[cfg(any(target_os = "linux", windows))]
        if self
            .capture
            .as_ref()
            .is_some_and(|(owner, _)| owner.tab == tab)
        {
            destination.capture = self.capture.take();
            self.hide_capture_indicator();
        }
        #[cfg(target_os = "linux")]
        if self
            .location
            .as_ref()
            .is_some_and(|(owner, _, _)| owner.tab == tab)
        {
            destination.location = self.location.take();
        }
    }

    pub(super) fn close(&mut self) {
        if let Some(prompt) = self.prompt.take() {
            unsafe { gtk_widget_destroy(prompt.dialog) };
        }
        #[cfg(target_os = "linux")]
        self.location.take();
        #[cfg(any(target_os = "linux", windows))]
        self.capture.take();
        #[cfg(any(target_os = "linux", windows))]
        self.display.take();
    }
}

fn decision_index(decision: Decision) -> i32 {
    match decision {
        Decision::Ask => 0,
        Decision::Allow => 1,
        Decision::Block => 2,
    }
}

extern "C" fn changed(combo: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        let panel = &state.site_permissions;
        let (Some(target), Some(row)) = (
            panel.panel_target.clone(),
            panel.rows.iter().find(|row| row.combo == combo),
        ) else {
            return 0;
        };
        if state
            .current()
            .and_then(|index| Target::for_tab(&state.tabs[index]))
            .as_ref()
            != Some(&target)
        {
            return 0;
        }
        let index = unsafe { gtk_combo_box_get_active(combo) };
        let decision = match index {
            0 | 3 => Decision::Ask,
            1 => Decision::Allow,
            2 => Decision::Block,
            _ => return 0,
        };
        let kind = row.kind;
        if let Err(error) = state
            .site_permissions
            .set_decision(&target, kind, decision, index == 3)
        {
            eprintln!("Hayate site permissions: {error}");
            state.site_permissions.show(Some(target));
        } else {
            state.refresh_site_permissions(&target.origin);
            state.poll_site_permissions();
        }
        0
    });
}

extern "C" fn stop_display(_: *mut Widget, data: *mut c_void) {
    callback(data, |_state| {
        #[cfg(any(target_os = "linux", windows))]
        _state.end_capture(true);
        0
    });
}

extern "C" fn stop_capture(_: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        #[cfg(any(target_os = "linux", windows))]
        state.end_capture(false);
        #[cfg(not(any(target_os = "linux", windows)))]
        let _ = state;
        0
    });
}

extern "C" fn respond(dialog: *mut Widget, response: i32, data: *mut c_void) {
    callback(data, |state| {
        if let Some(prompt) = state.site_permissions.prompt.take() {
            unsafe { gtk_widget_destroy(dialog) };
            if !state.current_permission_tab(&prompt.target) {
                state.permission_reply(&prompt.target, prompt.request.id, Outcome::Denied);
                return 0;
            }
            #[cfg(any(target_os = "linux", windows))]
            if matches!(prompt.request.operation, Operation::Display) {
                state.approve_display(prompt, response);
                return 0;
            }
            let once = response == RESPONSE_ALLOW_ONCE;
            let decision = match response {
                -3 => Decision::Allow,
                -2 => Decision::Block,
                _ => Decision::Ask,
            };
            if once || decision != Decision::Ask {
                let kinds = match &prompt.request.operation {
                    Operation::Capture(request) => request.kinds().collect(),
                    operation => vec![operation.kind()],
                };
                for kind in kinds {
                    if state
                        .site_permissions
                        .book
                        .decision(&prompt.target.origin, kind)
                        == Decision::Ask
                    {
                        if once {
                            state.site_permissions.temporary.allow(&prompt.target, kind);
                        } else if let Err(error) = state.site_permissions.set_decision(
                            &prompt.target,
                            kind,
                            decision,
                            false,
                        ) {
                            eprintln!("Hayate site permissions: {error}");
                        }
                    }
                }
            }
            state.refresh_site_permissions(&prompt.target.origin);
            state.run_site_permission(prompt.target, prompt.request, false);
        }
        0
    });
}

impl State {
    fn permission_module_enabled(&self, kind: Kind) -> bool {
        match kind {
            Kind::Display => self.modules.screen_share,
            Kind::Camera => self.modules.camera,
            Kind::Microphone => self.modules.microphone,
            Kind::Notifications => self.modules.notifications,
            _ => true,
        }
    }

    fn permission_tab(&self, target: &Target) -> Option<&Tab> {
        self.tabs
            .iter()
            .find(|tab| Target::for_tab(tab).as_ref() == Some(target))
    }

    fn current_permission_tab(&self, target: &Target) -> bool {
        self.current()
            .and_then(|index| Target::for_tab(&self.tabs[index]))
            .as_ref()
            == Some(target)
    }

    fn permission_reply(&self, target: &Target, id: u64, outcome: Outcome) {
        if let Some(tab) = self.permission_tab(target) {
            let _ = tab.commands.send(Command::SitePermissionResult {
                version: target.version,
                document: target.document,
                id,
                outcome,
            });
        }
    }

    pub(super) fn refresh_site_permissions(&self, origin: &str) {
        for tab in &self.tabs {
            if let Some(target) = Target::for_tab(tab)
                && target.origin == origin
            {
                let _ = tab.commands.send(Command::SitePermissions {
                    version: target.version,
                    document: target.document,
                    decisions: self.site_permissions.decisions(&target),
                });
            }
        }
    }

    pub(super) fn run_site_permission(
        &mut self,
        target: Target,
        request: Request,
        may_prompt: bool,
    ) {
        if self.permission_tab(&target).is_none() {
            return;
        }
        #[cfg(any(target_os = "linux", windows))]
        match request.operation {
            Operation::Display => {
                self.request_display(target, request);
                return;
            }
            Operation::Capture(capture) => {
                self.start_device_capture(target, request, capture, may_prompt);
                return;
            }
            Operation::StopCapture { track, kind } => {
                if kind == Kind::Camera
                    && self
                        .site_permissions
                        .display
                        .as_ref()
                        .is_some_and(|(owner, capture)| {
                            owner.same_document(&target) && capture.id == track
                        })
                {
                    self.end_capture(true);
                } else if let Some((owner, capture)) = self.site_permissions.capture.as_mut()
                    && owner.same_document(&target)
                    && capture.id == track
                {
                    capture.stop(kind);
                    let ended = owner.clone();
                    if let Some(host) = self.rtc_capture_host(&ended) {
                        host.end_capture(ended.tab, ended.version, ended.document, track, kind);
                    }
                }
                self.permission_reply(&target, request.id, Outcome::Complete);
                return;
            }
            _ => {}
        }
        let id = request.id;
        let kind = request.operation.kind();
        let decision = if self.permission_module_enabled(kind) {
            self.site_permissions.decision(&target, kind)
        } else {
            Decision::Block
        };
        if matches!(request.operation, Operation::Query(_)) {
            self.permission_reply(&target, id, Outcome::Decision(decision));
            return;
        }
        let can_prompt = !matches!(request.operation, Operation::Notify { .. });
        if may_prompt
            && can_prompt
            && decision == Decision::Ask
            && self.current_permission_tab(&target)
            && self.site_permissions.prompt.is_none()
        {
            self.show_permission_prompt(target, request);
            return;
        }
        let outcome = match request.operation {
            Operation::AskNotifications => Outcome::Decision(decision),
            _ if decision != Decision::Allow || !self.current_permission_tab(&target) => {
                Outcome::Denied
            }
            Operation::Notify { title, body } => {
                let title = title.chars().take(160).collect::<String>();
                let body = body.chars().take(400).collect::<String>();
                // The browser owns the origin label and displays page strings as plain text.
                let site = crate::ui_format!("{} · 通知", "{} · Notification", target.origin);
                let message = if body.is_empty() {
                    title
                } else {
                    format!("{title}\n{body}")
                };
                unsafe {
                    gtk_label_set_text(self.site_permissions.notice_title, ctext(&site).as_ptr());
                    gtk_label_set_text(self.site_permissions.notice_body, ctext(&message).as_ptr());
                    gtk_popover_popup(self.site_permissions.notice);
                }
                self.site_permissions.notice_expiry =
                    Some((Instant::now() + Duration::from_secs(6), target.clone()));
                Outcome::Complete
            }
            Operation::ClipboardWrite(text) if text.len() <= 256 * 1024 => {
                super::context_menu::copy_text(self.window, &text);
                Outcome::Complete
            }
            Operation::ClipboardRead => {
                let clipboard = unsafe {
                    gtk_clipboard_get_for_display(
                        gtk_widget_get_display(self.window),
                        gdk_atom_intern_static_string(c"CLIPBOARD".as_ptr()),
                    )
                };
                let text = if clipboard.is_null() {
                    ptr::null_mut()
                } else {
                    unsafe { gtk_clipboard_wait_for_text(clipboard) }
                };
                if text.is_null() {
                    Outcome::Text(String::new())
                } else {
                    let raw = unsafe { std::ffi::CStr::from_ptr(text) };
                    let result = if raw.to_bytes().len() <= 256 * 1024 {
                        Outcome::Text(raw.to_string_lossy().into_owned())
                    } else {
                        Outcome::Unavailable
                    };
                    unsafe { g_free(text.cast()) };
                    result
                }
            }
            Operation::Locate {
                precise,
                timeout_ms,
            } => {
                if timeout_ms == 0 {
                    Outcome::Timeout
                } else {
                    #[cfg(target_os = "linux")]
                    if self.site_permissions.location.is_none()
                        && let Some(job) = location::Job::start(precise, timeout_ms)
                    {
                        self.site_permissions.location = Some((target, id, job));
                        return;
                    }
                    #[cfg(not(target_os = "linux"))]
                    let _ = precise;
                    Outcome::Unavailable
                }
            }
            _ => Outcome::Unavailable,
        };
        self.permission_reply(&target, id, outcome);
    }

    fn show_permission_prompt(&mut self, target: Target, request: Request) {
        unsafe {
            gtk_popover_popdown(self.site_popover);
            let shell = super::modal::Dialog::new(
                self.window,
                crate::ui!(c"サイトの権限", c"Site permissions"),
            );
            let dialog = shell.widget;
            gtk_window_set_default_size(
                dialog,
                crate::desktop::dpi::px(420),
                crate::desktop::dpi::px(-1),
            );
            let content = shell.content;
            for set in [
                gtk_widget_set_margin_start,
                gtk_widget_set_margin_end,
                gtk_widget_set_margin_top,
                gtk_widget_set_margin_bottom,
            ] {
                set(content, 16);
            }
            let origin = gtk_label_new(ctext(&target.origin).as_ptr());
            gtk_label_set_xalign(origin, 0.0);
            gtk_label_set_line_wrap(origin, 1);
            gtk_label_set_line_wrap_mode(origin, 2);
            style_class(origin, c"title");
            let requested = match request.operation {
                Operation::Capture(media) => media
                    .kinds()
                    .map(|kind| label(kind).to_string_lossy())
                    .collect::<Vec<_>>()
                    .join(crate::ui!("と", " and ")),
                _ => label(request.operation.kind())
                    .to_string_lossy()
                    .into_owned(),
            };
            let question = crate::ui_format!(
                "このサイトに「{requested}」を許可しますか？",
                "Allow this site to use {requested}?"
            );
            let question = gtk_label_new(ctext(&question).as_ptr());
            gtk_label_set_xalign(question, 0.0);
            gtk_label_set_line_wrap(question, 1);
            gtk_box_pack_start(content, origin, 0, 0, 4);
            gtk_box_pack_start(content, question, 0, 0, 5);
            shell.button(crate::ui!(c"閉じる", c"Close"), -6);
            shell.button(crate::ui!(c"ブロック", c"Block"), -2);
            shell.button(
                crate::ui!(c"このページだけ許可", c"Allow on this page only"),
                RESPONSE_ALLOW_ONCE,
            );
            shell.button(crate::ui!(c"常に許可", c"Always allow"), -3);
            shell.default(-6);
            shell.on_response(respond, self.callbacks);
            self.site_permissions.prompt = Some(Prompt {
                #[cfg(any(target_os = "linux", windows))]
                monitors: Vec::new(),
                target,
                request,
                dialog,
            });
            gtk_widget_show_all(dialog);
        }
    }

    pub(super) fn poll_site_permissions(&mut self) {
        if !self.site_permissions.temporary.0.is_empty() {
            self.site_permissions.temporary.0.retain(|(target, _)| {
                self.tabs
                    .iter()
                    .find(|tab| tab.id == target.tab)
                    .and_then(Target::for_tab)
                    .is_some_and(|current| current.same_document(target))
            });
        }
        #[cfg(any(target_os = "linux", windows))]
        {
            self.poll_capture(false);
            self.poll_capture(true);
        }
        if self
            .site_permissions
            .notice_expiry
            .as_ref()
            .is_some_and(|(time, target)| {
                *time <= Instant::now() || !self.current_permission_tab(target)
            })
        {
            self.site_permissions.notice_expiry = None;
            unsafe { gtk_popover_popdown(self.site_permissions.notice) };
        }
        if self
            .site_permissions
            .prompt
            .as_ref()
            .is_some_and(|prompt| !self.current_permission_tab(&prompt.target))
        {
            if let Some(prompt) = self.site_permissions.prompt.take() {
                unsafe { gtk_widget_destroy(prompt.dialog) };
                self.permission_reply(&prompt.target, prompt.request.id, Outcome::Denied);
            }
        }
        #[cfg(target_os = "linux")]
        if let Some((target, id, job)) = self.site_permissions.location.take() {
            if self.current_permission_tab(&target)
                && self.site_permissions.decision(&target, Kind::Location) == Decision::Allow
            {
                if let Some(result) = job.result() {
                    self.permission_reply(&target, id, result);
                } else {
                    self.site_permissions.location = Some((target, id, job));
                }
            } else {
                self.permission_reply(&target, id, Outcome::Denied);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temporary_permission_survives_clicks_and_stays_in_one_document_and_tab() {
        let target = Target {
            tab: 1,
            version: 2,
            document: 3,
            origin: "https://example.test".into(),
        };
        let mut grants = TemporaryGrants::default();
        grants.allow(&target, Kind::ClipboardWrite);
        grants.allow(&target, Kind::ClipboardWrite);
        assert_eq!(grants.0.len(), 1);
        assert!(grants.allows(&target, Kind::ClipboardWrite));
        assert!(!grants.allows(&target, Kind::ClipboardRead));
        assert!(!grants.allows(
            &Target {
                tab: 2,
                ..target.clone()
            },
            Kind::ClipboardWrite
        ));
        assert!(!grants.allows(
            &Target {
                document: 4,
                ..target.clone()
            },
            Kind::ClipboardWrite
        ));
        assert!(grants.allows(
            &Target {
                version: 4,
                ..target.clone()
            },
            Kind::ClipboardWrite
        ));
        grants.revoke(&target.origin, Kind::ClipboardWrite);
        assert!(!grants.allows(&target, Kind::ClipboardWrite));
    }

    #[test]
    fn site_permissions_survive_restart_and_keep_origins_and_private_windows_separate() {
        let dir = tempfile::tempdir().unwrap();
        let origin = "https://example.test";
        let mut book = Book::open(Some(dir.path()));
        book.set(origin, Kind::Notifications, Decision::Allow)
            .unwrap();
        drop(book);
        let mut book = Book::open(Some(dir.path()));
        assert_eq!(book.decision(origin, Kind::Notifications), Decision::Allow);
        assert_eq!(
            book.decision("https://example.test:8443", Kind::Notifications),
            Decision::Ask
        );
        assert_eq!(
            book.decision(origin, Kind::Camera),
            if Kind::Camera.supported() {
                Decision::Ask
            } else {
                Decision::Block
            }
        );
        assert_eq!(
            Book::open(None).decision(origin, Kind::Notifications),
            Decision::Ask
        );
        book.set(origin, Kind::Notifications, Decision::Ask)
            .unwrap();
        assert_eq!(book.decision(origin, Kind::Notifications), Decision::Ask);
    }
}

#[cfg(any(target_os = "linux", windows))]
impl State {
    pub(super) fn sync_capture_modules(&mut self) {
        if !self.modules.screen_share {
            self.end_capture(true);
            if self
                .site_permissions
                .prompt
                .as_ref()
                .is_some_and(|p| matches!(p.request.operation, Operation::Display))
                && let Some(p) = self.site_permissions.prompt.take()
            {
                unsafe { gtk_widget_destroy(p.dialog) };
                self.permission_reply(&p.target, p.request.id, Outcome::Denied);
            }
        }
        if self
            .site_permissions
            .capture
            .as_ref()
            .is_some_and(|(_, capture)| {
                capture
                    .live()
                    .any(|kind| !self.permission_module_enabled(kind))
            })
        {
            self.end_capture(false);
        }
    }

    fn start_device_capture(
        &mut self,
        target: Target,
        request: Request,
        media: crate::browser::permissions::CaptureRequest,
        may_prompt: bool,
    ) {
        let id = request.id;
        let decisions = &self.site_permissions;
        if !self.current_permission_tab(&target)
            || media.kinds().any(|kind| {
                !self.permission_module_enabled(kind)
                    || decisions.decision(&target, kind) == Decision::Block
            })
        {
            self.permission_reply(&target, id, Outcome::Denied);
            return;
        }
        if media
            .kinds()
            .any(|kind| decisions.decision(&target, kind) == Decision::Ask)
        {
            if may_prompt && self.site_permissions.prompt.is_none() {
                self.show_permission_prompt(target, request);
            } else {
                self.permission_reply(&target, id, Outcome::Denied);
            }
            return;
        }
        if self.site_permissions.capture.is_some() {
            self.permission_reply(&target, id, Outcome::DeviceBusy);
            return;
        }
        match capture::Capture::start(id, media) {
            Ok(capture) => self.site_permissions.capture = Some((target, capture)),
            Err(capture::Failure::NotFound) => {
                self.permission_reply(&target, id, Outcome::DeviceNotFound)
            }
            #[cfg(windows)]
            Err(capture::Failure::Denied) => self.permission_reply(&target, id, Outcome::Denied),
            Err(capture::Failure::Busy) => self.permission_reply(&target, id, Outcome::DeviceBusy),
        }
    }

    fn capture_reply(&self, owner: &Target, id: u64, outcome: Outcome) {
        if let Some(tab) = self.capture_tab(owner) {
            let _ = tab.commands.send(Command::SitePermissionResult {
                version: tab.version,
                document: owner.document,
                id,
                outcome,
            });
        }
    }

    fn capture_tab(&self, owner: &Target) -> Option<&Tab> {
        self.tabs
            .iter()
            .find(|tab| Target::for_tab(tab).is_some_and(|target| target.same_document(owner)))
    }

    pub(super) fn rtc_capture_granted(
        &self,
        tab: u64,
        version: u64,
        document: u64,
        track: u64,
        kind: Kind,
    ) -> Option<u64> {
        if kind == Kind::Camera
            && self.modules.screen_share
            && let Some((owner, display)) = &self.site_permissions.display
            && display.id == track
            && display.ready
            && owner.tab == tab
            && owner.document == document
            && self
                .current()
                .and_then(|i| Target::for_tab(&self.tabs[i]))
                .is_some_and(|t| t.version == version && t.same_document(owner))
        {
            return Some(owner.version);
        }
        self.site_permissions
            .capture
            .as_ref()
            .filter(|(owner, capture)| {
                owner.tab == tab
                    && owner.document == document
                    && self.tabs.iter().any(|t| {
                        t.id == tab && t.version == version && t.permission_document == document
                    })
                    && capture.id == track
                    && capture.ready
                    && capture.live().any(|live| live == kind)
                    && self
                        .current()
                        .and_then(|idx| Target::for_tab(&self.tabs[idx]))
                        .is_some_and(|current| current.same_document(owner))
                    && self.site_permissions.book.decision(&owner.origin, kind) == Decision::Allow
            })
            .map(|(owner, _)| owner.version)
    }

    fn rtc_capture_host(
        &mut self,
        owner: &Target,
    ) -> Option<&mut crate::browser::rtc_document::Document> {
        let tab = self.tabs.iter_mut().find(|tab| {
            tab.id == owner.tab
                && tab.permission_document == owner.document
                && Target::for_tab(tab).is_some_and(|target| target.same_document(owner))
        })?;
        let (version, document, host) = tab.rtc_host.as_mut()?;
        (*version == tab.version && *document == owner.document).then_some(host)
    }

    pub(super) fn end_rtc_capture_for_tab(&mut self, tab: u64) {
        if self
            .site_permissions
            .display
            .as_ref()
            .is_some_and(|(owner, _)| owner.tab == tab)
        {
            self.end_capture(true);
        }
        if self
            .site_permissions
            .capture
            .as_ref()
            .is_some_and(|(owner, _)| owner.tab == tab)
        {
            self.end_capture(false);
        }
    }

    fn capture_slot(&mut self, display: bool) -> &mut Option<(Target, capture::Capture)> {
        if display {
            &mut self.site_permissions.display
        } else {
            &mut self.site_permissions.capture
        }
    }

    fn end_capture(&mut self, display: bool) {
        if display {
            unsafe { gtk_widget_set_visible(self.site_permissions.display_button, 0) }
        } else {
            self.site_permissions.hide_capture_indicator();
        }
        if let Some((owner, capture)) = self.capture_slot(display).take() {
            if let Some(host) = self.rtc_capture_host(&owner) {
                for kind in capture.live() {
                    host.end_capture(owner.tab, owner.version, owner.document, capture.id, kind);
                }
            }
            if !capture.ready {
                self.capture_reply(&owner, capture.id, Outcome::Denied);
            } else if let Some(tab) = self.capture_tab(&owner) {
                for kind in capture.live() {
                    let _ = tab.commands.send(Command::MediaEnded {
                        version: tab.version,
                        document: owner.document,
                        track: capture.id,
                        kind,
                    });
                }
            }
        }
    }

    fn poll_capture(&mut self, display: bool) {
        let Some((owner, capture)) = (if display {
            &self.site_permissions.display
        } else {
            &self.site_permissions.capture
        }) else {
            return;
        };
        let valid = self
            .current()
            .and_then(|index| Target::for_tab(&self.tabs[index]))
            .is_some_and(|target| target.same_document(owner))
            && if display {
                self.modules.screen_share
            } else {
                capture
                    .live()
                    .all(|kind| self.site_permissions.decision(owner, kind) == Decision::Allow)
            };
        if !valid {
            self.end_capture(display);
            return;
        }
        let (owner, mut capture) = self.capture_slot(display).take().unwrap();
        if !capture.ready {
            match capture.poll_start() {
                Ok(false) => {
                    *self.capture_slot(display) = Some((owner, capture));
                    return;
                }
                Ok(true) => self.capture_reply(
                    &owner,
                    capture.id,
                    if display {
                        Outcome::Display { track: capture.id }
                    } else {
                        Outcome::Captured {
                            track: capture.id,
                            request: capture.request,
                        }
                    },
                ),
                Err(error) => {
                    let outcome = match error {
                        capture::Failure::NotFound => Outcome::DeviceNotFound,
                        #[cfg(windows)]
                        capture::Failure::Denied => Outcome::Denied,
                        capture::Failure::Busy => Outcome::DeviceBusy,
                    };
                    if display {
                        self.end_capture(true);
                    }
                    self.capture_reply(&owner, capture.id, outcome);
                    return;
                }
            }
        }
        let (samples, ended) = capture.poll();
        if !samples.is_empty()
            && let Some(monitor) = &capture.monitor
            && !display::available(self.window).is_ok_and(|list| list.contains(monitor))
        {
            self.site_permissions.display = Some((owner, capture));
            self.end_capture(true);
            return;
        }
        if let Some(host) = self.rtc_capture_host(&owner) {
            for kind in &ended {
                host.end_capture(owner.tab, owner.version, owner.document, capture.id, *kind);
            }
            for sample in &samples {
                if !ended.contains(&sample.kind) {
                    host.submit_capture(owner.tab, owner.version, owner.document, sample);
                }
            }
        }
        if let Some(tab) = self.capture_tab(&owner) {
            for sample in samples {
                let _ = tab.commands.send(Command::MediaSample {
                    version: tab.version,
                    document: owner.document,
                    sample,
                });
            }
            for kind in ended {
                let _ = tab.commands.send(Command::MediaEnded {
                    version: tab.version,
                    document: owner.document,
                    track: capture.id,
                    kind,
                });
            }
        }
        if display {
            if capture.live().next().is_some() {
                self.site_permissions.display = Some((owner, capture));
            } else {
                self.end_capture(true);
            }
            return;
        }
        let label = match (
            capture.live().any(|kind| kind == Kind::Camera),
            capture.live().any(|kind| kind == Kind::Microphone),
        ) {
            (true, true) => crate::ui!(c"カメラ・マイクを停止", c"Stop camera and microphone"),
            (true, false) => crate::ui!(c"カメラを停止", c"Stop camera"),
            (false, true) => crate::ui!(c"マイクを停止", c"Stop microphone"),
            (false, false) => {
                self.site_permissions.hide_capture_indicator();
                return;
            }
        };
        unsafe {
            set_action_label(self.site_permissions.capture_button, label.as_ptr());
            gtk_widget_set_visible(self.site_permissions.capture_button, 1);
        }
        *self.capture_slot(display) = Some((owner, capture));
    }
}
