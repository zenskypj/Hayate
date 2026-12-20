//! A separate reader keeps draining each renderer even while navigation blocks.
use super::*;
use std::{
    collections::VecDeque,
    io::{self, BufRead, Read, Write},
    sync::Mutex,
};

const LIMIT: usize = 2 * 1024 * 1024;
#[derive(Default)]
struct Lines {
    entries: VecDeque<String>,
    bytes: usize,
    revision: u64,
    dropped: u64,
}
impl Lines {
    fn text(&self) -> String {
        let mut text = String::with_capacity(self.bytes);
        if self.dropped > 0 {
            text.push_str(&crate::ui_format!(
                "古いログ {} 行を省略しました。\n",
                "Omitted {} older log lines.\n",
                self.dropped
            ));
        }
        for line in &self.entries {
            text.push_str(line);
        }
        text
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
        log.entries.push_back(line);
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
}
impl Panel {
    pub(super) fn new(parent: *mut Widget, history: Arc<History>) -> Box<Self> {
        unsafe {
            let shell = modal::Dialog::new(
                parent,
                crate::ui!(c"開発者コンソール", c"Developer console"),
            );
            let dialog = shell.widget;
            gtk_window_set_modal(dialog, 0);
            gtk_window_set_default_size(
                dialog,
                crate::desktop::dpi::px(940),
                crate::desktop::dpi::px(620),
            );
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
            shell.button(crate::ui!(c"すべてコピー", c"Copy all"), 1);
            shell.button(crate::ui!(c"クリア", c"Clear"), 2);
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
            });
            shell.on_response(response, ptr::from_ref(&*panel).cast_mut().cast());
            panel
        }
    }
    pub(super) fn show(&self, parent: *mut Widget) {
        unsafe {
            gtk_window_set_transient_for(self.dialog, parent);
            gtk_widget_show_all(self.dialog);
            gtk_window_present(self.dialog);
        }
        self.refresh();
    }
    pub(super) fn refresh(&self) {
        unsafe {
            if self.paused.get() || gtk_widget_get_visible(self.dialog) == 0 {
                return;
            }
            let adj = gtk_scrolled_window_get_vadjustment(self.scroll);
            let bottom = gtk_adjustment_get_upper(adj) - gtk_adjustment_get_page_size(adj);
            if self.follow.replace(false) {
                gtk_adjustment_set_value(adj, bottom);
            }
            if Instant::now() < self.next.get() {
                return;
            }
            self.next.set(Instant::now() + Duration::from_millis(300));
            let text = {
                let log = self.history.0.lock().unwrap();
                if self.revision.replace(log.revision) == log.revision {
                    return;
                }
                log.text()
            };
            let y = gtk_adjustment_get_value(adj);
            self.follow.set(y >= bottom - 2.);
            gtk_text_buffer_set_text(
                gtk_text_view_get_buffer(self.view),
                text.as_ptr().cast(),
                text.len() as i32,
            );
            gtk_adjustment_set_value(adj, y);
        }
    }
}
extern "C" fn response(dialog: *mut Widget, value: c_int, data: *mut c_void) {
    unsafe {
        let panel = &*data.cast::<Panel>();
        match value {
            1 => {
                let text = panel.history.0.lock().unwrap().text();
                context_menu::copy_text(dialog, &text);
            }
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
            }
            2 => {
                gtk_text_buffer_set_text(gtk_text_view_get_buffer(panel.view), c"".as_ptr(), 0);
                let mut log = panel.history.0.lock().unwrap();
                *log = Lines {
                    revision: log.revision + 1,
                    ..Lines::default()
                };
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
    assert!(lines.text().ends_with("last�line\n"));
}
