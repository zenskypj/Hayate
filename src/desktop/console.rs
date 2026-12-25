//! A separate reader keeps draining each renderer even while navigation blocks.
pub(super) mod elements;
use super::*;
use std::{
    collections::VecDeque,
    io::{self, BufRead, Read, Write},
    sync::Mutex,
};

const LIMIT: usize = 2 * 1024 * 1024;
#[derive(Default)]
struct Lines {
    entries: VecDeque<Arc<str>>,
    bytes: usize,
    revision: u64,
    dropped: u64,
}
#[derive(Default)]
struct Snapshot {
    entries: Vec<Arc<str>>,
    dropped: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    All,
    JavaScript,
    Network,
    Rendering,
    Issues,
    Elements,
}

impl Mode {
    fn includes(self, kind: &str, issue: bool) -> bool {
        match self {
            Self::All => true,
            Self::JavaScript => matches!(
                kind,
                "log"
                    | "info"
                    | "debug"
                    | "warn"
                    | "error"
                    | "assert"
                    | "trace"
                    | "exception"
                    | "script"
            ),
            Self::Network => matches!(
                kind,
                "navigate"
                    | "navigation failed"
                    | "request"
                    | "request failed"
                    | "http"
                    | "headers"
                    | "body"
                    | "body failed"
                    | "fetch"
                    | "fetch headers"
                    | "fetch result"
                    | "font"
                    | "image"
            ),
            Self::Rendering => matches!(
                kind,
                "html"
                    | "page"
                    | "render"
                    | "decode"
                    | "images"
                    | "image"
                    | "image apply"
                    | "font"
                    | "UI"
            ),
            Self::Issues => issue,
            Self::Elements => false,
        }
    }
}

fn classify(line: &str) -> (&str, &str, bool) {
    let payload = if line.starts_with("[+") {
        line.splitn(3, "] [").nth(2).unwrap_or("")
    } else {
        line.strip_prefix('[').unwrap_or("")
    };
    let (kind, detail) = payload.split_once("] ").unwrap_or_default();
    let issue = matches!(kind, "warn" | "error" | "assert" | "exception")
        || kind.ends_with(" failed")
        || matches!(kind, "headers" | "fetch headers")
            && detail
                .split_whitespace()
                .next()
                .and_then(|s| s.parse::<u16>().ok())
                .is_some_and(|code| (400..600).contains(&code))
        || matches!(kind, "script" | "image" | "image apply" | "decode" | "font")
            && detail.contains("ok=false")
        || kind == "fetch result" && !detail.contains(" ok ");
    (kind, detail, issue)
}

impl Snapshot {
    fn render(&self, mode: Mode, search: &str) -> (String, String) {
        let mut text = String::new();
        let mut shown = 0;
        let mut issues = 0;
        let mut responses = 0;
        let mut cached = 0;
        let mut bytes = 0u64;
        let query = search.trim().to_lowercase();
        for line in &self.entries {
            let (kind, detail, issue) = classify(line);
            issues += usize::from(issue);
            if mode.includes(kind, issue)
                && (query.is_empty() || line.to_lowercase().contains(&query))
            {
                if mode == Mode::Network {
                    match kind {
                        "headers" | "fetch headers" => {
                            responses += 1;
                            cached += usize::from(detail.contains(" cache=true "));
                        }
                        "body" => {
                            if let Some(size) = detail
                                .split_whitespace()
                                .rev()
                                .nth(2)
                                .and_then(|s| s.parse::<u64>().ok())
                            {
                                bytes = bytes.saturating_add(size);
                            }
                        }
                        _ => {}
                    }
                }
                shown += 1;
                text.push_str(line);
            }
        }
        let mut summary = crate::ui_format!(
            "表示 {shown} / {}   全体の警告・エラー {issues}",
            "Showing {shown} / {}   Total issues {issues}",
            self.entries.len()
        );
        if mode == Mode::Network {
            summary.push_str(&crate::ui_format!(
                "   応答 {responses}   キャッシュ {cached}   本文 {bytes} B",
                "   Responses {responses}   Cached {cached}   Bodies {bytes} B"
            ));
        }
        if self.dropped != 0 {
            summary.push_str(&crate::ui_format!(
                "   省略 {}",
                "   Dropped {}",
                self.dropped
            ));
        }
        (text, summary)
    }
}
#[derive(Default)]
pub(super) struct History(Mutex<Lines>);
impl History {
    pub(super) fn capture(pipe: impl Read + Send + 'static) -> io::Result<Arc<Self>> {
        let history = Arc::new(Self::default());
        let output = history.clone();
        std::thread::Builder::new()
            .name("hayate-engine-errors".into())
            .spawn(move || {
                let mirror = !super::is_private()
                    && std::env::var_os("HAYATE_CONSOLE").is_some_and(|v| v == "1");
                let mut reader = io::BufReader::new(pipe);
                let mut bytes = Vec::new();
                loop {
                    bytes.clear();
                    match reader.by_ref().take(16384).read_until(b'\n', &mut bytes) {
                        Ok(0) => break,
                        Ok(_) => {
                            let line = String::from_utf8_lossy(&bytes);
                            output.push(&line);
                            // Preserve existing stderr diagnostics. Page messages go to
                            // the terminal only when explicitly requested.
                            if mirror || !line.starts_with("[+") {
                                let _ = writeln!(
                                    io::stderr().lock(),
                                    "{}",
                                    line.trim_end().replace(char::is_control, " ")
                                );
                            }
                        }
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    }
                }
                output.push("[engine] stderr closed");
            })?;
        Ok(history)
    }

    pub(super) fn push(&self, line: &str) {
        let line = line.trim_end_matches(['\r', '\n']).replace('\0', "�") + "\n";
        let mut log = self.0.lock().unwrap();
        log.bytes += line.len();
        log.entries.push_back(line.into());
        log.revision += 1;
        while log.bytes > LIMIT || log.entries.len() > 10000 {
            log.bytes -= log.entries.pop_front().unwrap().len();
            log.dropped += 1;
        }
    }
}

pub(super) struct Panel {
    dialog: *mut Widget,
    view: *mut Widget,
    scroll: *mut Widget,
    history: Arc<History>,
    revision: Cell<u64>,
    next: Cell<Instant>,
    follow: Cell<bool>,
    pause: *mut Widget,
    paused: Cell<bool>,
    mode: *mut Widget,
    search: *mut Widget,
    status: *mut Widget,
    inspect: *mut Widget,
    clear: *mut Widget,
    snapshot: RefCell<Snapshot>,
    displayed: RefCell<String>,
    dirty: Cell<bool>,
    version: Cell<Option<u64>>,
    serial: Cell<u64>,
    log_query: RefCell<String>,
    selector: RefCell<String>,
    in_elements: Cell<bool>,
}
impl Panel {
    pub(super) fn new(parent: *mut Widget, history: Arc<History>) -> Box<Self> {
        unsafe {
            let shell = modal::Dialog::new(parent, crate::ui!(c"開発者ツール", c"Developer tools"));
            let dialog = shell.widget;
            gtk_window_set_modal(dialog, 0);
            gtk_window_set_default_size(
                dialog,
                crate::desktop::dpi::px(940),
                crate::desktop::dpi::px(620),
            );
            let bar = gtk_box_new(0, dpi::px(8));
            let mode = gtk_combo_box_text_new();
            for label in [
                crate::ui!(c"すべてのログ", c"All logs"),
                c"JavaScript",
                crate::ui!(c"ネットワーク", c"Network"),
                crate::ui!(c"描画", c"Rendering"),
                crate::ui!(c"警告・エラー", c"Issues"),
                crate::ui!(c"要素 (DOM)", c"Elements (DOM)"),
            ] {
                gtk_combo_box_text_append_text(mode, label.as_ptr());
            }
            gtk_combo_box_set_active(mode, 0);
            let search = gtk_entry_new();
            gtk_entry_set_max_length(search, 512);
            let inspect =
                gtk_button_new_with_label(crate::ui!(c"調査・更新", c"Inspect / refresh").as_ptr());
            let status = gtk_label_new(c"".as_ptr());
            gtk_box_pack_start(bar, mode, 0, 0, 0);
            gtk_box_pack_start(bar, search, 1, 1, 0);
            gtk_box_pack_start(bar, inspect, 0, 0, 0);
            gtk_box_pack_start(shell.content, bar, 0, 0, 4);
            gtk_box_pack_start(shell.content, status, 0, 0, 2);
            let warning = crate::ui!(
                c"共有前に URL やサイトの出力に個人情報がないか確認してください。",
                c"Check URLs and site output for private information before sharing."
            );
            let note = gtk_label_new(warning.as_ptr());
            gtk_box_pack_start(shell.content, note, 0, 0, 4);
            let scroll = gtk_scrolled_window_new(ptr::null_mut(), ptr::null_mut());
            let view = gtk_text_view_new();
            gtk_text_view_set_editable(view, 0);
            gtk_text_view_set_monospace(view, 1);
            gtk_container_add(scroll, view);
            gtk_box_pack_start(shell.content, scroll, 1, 1, 0);
            let pause = shell.button(crate::ui!(c"一時停止", c"Pause"), 3);
            shell.button(crate::ui!(c"表示をコピー", c"Copy visible"), 1);
            let clear = shell.button(crate::ui!(c"ログ消去", c"Clear logs"), 2);
            shell.button(crate::ui!(c"閉じる", c"Close"), -6);
            let panel = Box::new(Self {
                dialog,
                view,
                scroll,
                history,
                revision: Cell::new(u64::MAX),
                next: Cell::new(Instant::now()),
                follow: Cell::new(true),
                pause,
                paused: Cell::new(false),
                mode,
                search,
                inspect,
                clear,
                status,
                snapshot: RefCell::default(),
                displayed: RefCell::default(),
                dirty: Cell::new(true),
                version: Cell::new(None),
                serial: Cell::new(0),
                log_query: RefCell::default(),
                selector: RefCell::default(),
                in_elements: Cell::new(false),
            });
            let data = ptr::from_ref(&*panel).cast_mut().cast();
            shell.on_response(response, data);
            connect(mode, c"changed", mode_changed as *const _, data);
            connect(search, c"changed", search_changed as *const _, data);
            connect(search, c"activate", submit as *const _, data);
            connect(inspect, c"clicked", submit as *const _, data);
            panel.configure();
            panel
        }
    }
    pub(super) fn show(&self, parent: *mut Widget) {
        unsafe {
            gtk_window_set_transient_for(self.dialog, parent);
            gtk_widget_show_all(self.dialog);
            gtk_window_present(self.dialog);
        }
        self.configure();
    }
    fn mode(&self) -> Mode {
        match unsafe { gtk_combo_box_get_active(self.mode) } {
            1 => Mode::JavaScript,
            2 => Mode::Network,
            3 => Mode::Rendering,
            4 => Mode::Issues,
            5 => Mode::Elements,
            _ => Mode::All,
        }
    }
    fn configure(&self) {
        let dom = self.mode() == Mode::Elements;
        unsafe {
            gtk_widget_set_visible(self.inspect, dom.into());
            gtk_widget_set_sensitive(self.clear, (!dom).into());
            gtk_widget_set_sensitive(self.pause, (!dom).into());
            let hint = if dom {
                crate::ui!(
                    c"CSS セレクター（例 main > p）を入力して Enter。空欄でツリー表示",
                    c"CSS selector (e.g. main > p) + Enter, blank for tree"
                )
            } else {
                crate::ui!(c"ログを検索", c"Filter logs")
            };
            gtk_entry_set_placeholder_text(self.search, hint.as_ptr());
            if self.in_elements.replace(dom) != dom {
                let query = if dom { &self.selector } else { &self.log_query };
                let value = ctext(&query.borrow());
                gtk_entry_set_text(self.search, value.as_ptr());
            }
        }
        self.dirty.set(true);
    }
    fn display(&self, text: String, status: &str, reset: bool) {
        unsafe {
            gtk_label_set_text(self.status, ctext(status).as_ptr());
            let adj = gtk_scrolled_window_get_vadjustment(self.scroll);
            let y = gtk_adjustment_get_value(adj);
            let bottom = gtk_adjustment_get_upper(adj) - gtk_adjustment_get_page_size(adj);
            self.follow.set(!reset && y >= bottom - 2.);
            gtk_text_buffer_set_text(
                gtk_text_view_get_buffer(self.view),
                text.as_ptr().cast(),
                text.len() as i32,
            );
            gtk_adjustment_set_value(adj, if reset { 0. } else { y });
            *self.displayed.borrow_mut() = text;
        }
    }
    pub(super) fn inspected(&self, version: u64, serial: u64, text: String) {
        if self.version.get() == Some(version)
            && self.serial.get() == serial
            && self.in_elements.get()
        {
            self.display(
                text,
                crate::ui!(
                    "DOM スナップショット · 更新は Enter",
                    "DOM snapshot · Enter to refresh"
                ),
                true,
            );
        }
    }
    pub(super) fn refresh(&self, version: u64, commands: &engine::Tab) {
        unsafe {
            if gtk_widget_get_visible(self.dialog) == 0 {
                return;
            }
            if self.follow.replace(false) {
                let adj = gtk_scrolled_window_get_vadjustment(self.scroll);
                gtk_adjustment_set_value(
                    adj,
                    gtk_adjustment_get_upper(adj) - gtk_adjustment_get_page_size(adj),
                );
            }
        }
        let dirty = self.dirty.replace(false);
        if self.in_elements.get() {
            if !dirty && self.version.get() == Some(version) {
                return;
            }
            self.version.set(Some(version));
            let serial = self.serial.get() + 1;
            self.serial.set(serial);
            let selector = self.selector.borrow().clone();
            let status = if commands
                .send(Command::Inspect {
                    version,
                    serial,
                    selector,
                })
                .is_ok()
            {
                crate::ui!("調査中…", "Inspecting…")
            } else {
                crate::ui!("ページに接続できません。", "Page unavailable.")
            };
            self.display(String::new(), status, true);
            return;
        }
        if !dirty && (self.paused.get() || Instant::now() < self.next.get()) {
            return;
        }
        self.next.set(Instant::now() + Duration::from_millis(300));
        if !self.paused.get() {
            let log = self.history.0.lock().unwrap();
            if self.revision.replace(log.revision) != log.revision {
                *self.snapshot.borrow_mut() = Snapshot {
                    entries: log.entries.iter().cloned().collect(),
                    dropped: log.dropped,
                };
            } else if !dirty {
                return;
            }
        }
        let (text, status) = self
            .snapshot
            .borrow()
            .render(self.mode(), &self.log_query.borrow());
        self.display(text, &status, dirty && !self.log_query.borrow().is_empty());
    }
}

extern "C" fn mode_changed(_: *mut Widget, data: *mut c_void) {
    unsafe { &*data.cast::<Panel>() }.configure();
}
extern "C" fn search_changed(entry: *mut Widget, data: *mut c_void) {
    let panel = unsafe { &*data.cast::<Panel>() };
    let value = unsafe { read_c_string(gtk_entry_get_text(entry)) };
    if panel.in_elements.get() {
        *panel.selector.borrow_mut() = value;
    } else {
        *panel.log_query.borrow_mut() = value;
        panel.dirty.set(true);
    }
}
extern "C" fn submit(_: *mut Widget, data: *mut c_void) {
    unsafe { &*data.cast::<Panel>() }.dirty.set(true);
}
extern "C" fn response(dialog: *mut Widget, value: c_int, data: *mut c_void) {
    unsafe {
        let panel = &*data.cast::<Panel>();
        match value {
            1 => context_menu::copy_text(dialog, &panel.displayed.borrow()),
            3 => {
                let paused = !panel.paused.get();
                panel.paused.set(paused);
                set_action_label(
                    panel.pause,
                    if paused {
                        crate::ui!(c"再開", c"Resume")
                    } else {
                        crate::ui!(c"一時停止", c"Pause")
                    }
                    .as_ptr(),
                );
                if !paused {
                    panel.dirty.set(true);
                }
            }
            2 => {
                {
                    let mut log = panel.history.0.lock().unwrap();
                    *log = Lines {
                        revision: log.revision + 1,
                        ..Lines::default()
                    };
                }
                *panel.snapshot.borrow_mut() = Snapshot::default();
                panel.display(String::new(), "", true);
                panel.dirty.set(true);
            }
            _ => gtk_widget_set_visible(dialog, 0),
        }
    }
}
impl Drop for Panel {
    fn drop(&mut self) {
        unsafe {
            gtk_widget_destroy(self.dialog);
        }
    }
}

#[test]
fn bounded_history() {
    let log = History::default();
    for _ in 0..10002 {
        log.push("log");
    }
    log.push("last\0line");
    let lines = log.0.lock().unwrap();
    assert_eq!(lines.dropped, 3);
    assert_eq!(&**lines.entries.back().unwrap(), "last�line\n");
}

#[test]
fn filters_use_event_fields_and_intersect_search() {
    let snapshot = Snapshot {
        entries: [
            "[+0ms] [ThreadId(2)] [log] [error] Example\n",
            "[+1ms] [ThreadId(2)] [headers] 404 https://EXAMPLE.org/\n",
            "[+2ms] [ThreadId(2)] [warn] 警告\n",
            "[UI] first paint\n",
        ]
        .into_iter()
        .map(Arc::from)
        .collect(),
        dropped: 0,
    };
    assert_eq!(
        snapshot.render(Mode::Issues, "example").0,
        &*snapshot.entries[1]
    );
    assert_eq!(
        snapshot.render(Mode::JavaScript, "警告").0,
        &*snapshot.entries[2]
    );
    assert_eq!(snapshot.render(Mode::Network, "").0, &*snapshot.entries[1]);
    assert_eq!(
        snapshot.render(Mode::Rendering, "").0,
        &*snapshot.entries[3]
    );
    assert_eq!(snapshot.render(Mode::All, "").0.lines().count(), 4);
}

#[test]
fn network_summary_follows_filter() {
    let snapshot = Snapshot {
        entries: [
            "[+1ms] [ThreadId(2)] [headers] 200 https://example.org/ cache=true 3ms",
            "[+2ms] [ThreadId(2)] [body] https://example.org/ 12345 bytes 4ms",
            "[+3ms] [ThreadId(2)] [body] https://different.org/ 67890 bytes 1ms",
        ]
        .into_iter()
        .map(Arc::from)
        .collect(),
        dropped: 0,
    };
    let (_, summary) = snapshot.render(Mode::Network, "example");
    assert!(summary.contains("12345 B"), "{summary}");
}

#[test]
#[ignore = "requires a GTK display and a dedicated test process"]
fn panel_switches_modes_and_freezes_log_snapshot() {
    unsafe {
        assert_ne!(gtk_init_check(ptr::null_mut(), ptr::null_mut()), 0);
        let window = gtk_window_new(TOPLEVEL);
        let commands = engine::Tab::dormant(Arc::default());
        let history = Arc::new(History::default());
        history.push("[UI] first paint");
        let panel = Panel::new(window, history.clone());
        panel.show(window);
        panel.refresh(1, &commands);
        assert!(panel.displayed.borrow().contains("first paint"));
        modal::respond(panel.dialog, 3);
        history.push("[UI] second paint");
        gtk_entry_set_text(panel.search, c"paint".as_ptr());
        panel.refresh(1, &commands);
        assert!(!panel.displayed.borrow().contains("second"));
        gtk_combo_box_set_active(panel.mode, 5);
        gtk_entry_set_text(panel.search, c"main".as_ptr());
        panel.refresh(1, &commands);
        panel.inspected(1, panel.serial.get(), "<main>".into());
        panel.inspected(1, panel.serial.get() - 1, "stale".into());
        assert_eq!(&*panel.displayed.borrow(), "<main>");
        gtk_combo_box_set_active(panel.mode, 3);
        assert_eq!(&*panel.log_query.borrow(), "paint");
        modal::respond(panel.dialog, 3);
        panel.refresh(1, &commands);
        assert!(panel.displayed.borrow().contains("second"));
        modal::respond(panel.dialog, 2);
        panel.refresh(1, &commands);
        assert!(panel.displayed.borrow().is_empty());
        drop(panel);
        gtk_widget_destroy(window);
    }
}
