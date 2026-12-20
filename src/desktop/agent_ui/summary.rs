// The article stays in the page worker. Never add an excerpt to chat history,
// model context, command parsing, Markdown, or the clipboard transcript.
use super::*;
use std::sync::atomic::AtomicU64;

pub(super) fn request_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

pub(super) struct SummaryTarget {
    pub tab: TabTarget,
    document: u64,
    address: String,
}

impl SummaryTarget {
    fn current(&self, active: Option<&Tab>) -> bool {
        active.is_some_and(|t| {
            t.id == self.tab.id
                && t.version == self.tab.version
                && t.permission_document == self.document
                && t.committed == self.address
                && t.engine_online
                && t.cancel.is_none()
                && !t.pending_destination
                && !t.discarded
        })
    }
}

pub(super) struct Summary {
    pub target: SummaryTarget,
    pub request: Option<u64>,
    pub reply: Option<Outcome>,
    cancel: Arc<AtomicBool>,
    deadline: Instant,
}

impl Drop for Summary {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl Sidebar {
    pub(super) fn ask_summary(&mut self, tab: &Tab) {
        if !self.enabled || !self.local || super::super::is_private() {
            return;
        }
        self.clear_summary();
        let target = SummaryTarget {
            tab: TabTarget::new(tab),
            document: tab.permission_document,
            address: tab.committed.clone(),
        };
        if target.tab.origin.is_empty() || !target.current(Some(tab)) {
            self.set_status(crate::ui!(
                "Web ページの読み込み後にお試しください。",
                "Try again after the page loads."
            ));
            return;
        }
        unsafe {
            gtk_label_set_text(self.panels.local_origin, ctext(&target.tab.origin).as_ptr());
        }
        self.consent = Some(target);
        self.navigate(c"local-read");
    }

    pub(super) fn clear_summary(&mut self) {
        self.consent = None;
        if self.summary.take().is_some() {
            unsafe {
                gtk_label_set_text(self.excerpt, c"".as_ptr());
                gtk_widget_set_visible(self.excerpt, 0);
                gtk_widget_set_visible(self.empty, self.messages.is_empty().into());
            }
        }
    }

    pub(super) fn validate_summary(&mut self, active: Option<&Tab>) {
        if self.consent.as_ref().is_some_and(|t| !t.current(active)) {
            self.navigate(c"chat");
        }
        let Some(s) = self.summary.as_mut() else {
            return;
        };
        if !s.target.current(active) || !self.local || !self.enabled {
            self.clear_summary();
            return;
        }
        if s.request.is_none() {
            return;
        }
        let text = match s.reply.take() {
            Some(Outcome::ReadOnly(text)) => text,
            Some(Outcome::Handoff(_)) => crate::ui!(
                "認証や決済の可能性があるページは要約できません。",
                "Cannot summarize possible authentication or checkout pages."
            )
            .into(),
            None if Instant::now() < s.deadline => return,
            _ => crate::ui!(
                "本文を読み取れませんでした。もう一度お試しください。",
                "Could not read the text. Try again."
            )
            .into(),
        };
        s.request = None;
        self.show_excerpt(&text);
    }

    fn show_excerpt(&self, text: &str) {
        unsafe {
            gtk_widget_set_visible(self.empty, 0);
            gtk_label_set_text(self.excerpt, ctext(text).as_ptr());
            gtk_widget_set_visible(self.excerpt, 1);
            gtk_adjustment_set_value(gtk_scrolled_window_get_vadjustment(self.scroll), 0.);
        }
    }
}

pub(super) extern "C" fn local_read(_: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        let active = state.current().map(|i| &state.tabs[i]);
        let panel = &mut state.agent;
        let Some(target) = panel.consent.take() else {
            return 0;
        };
        panel.navigate(c"chat");
        if !panel.local || !panel.enabled || super::super::is_private() || !target.current(active) {
            return 0;
        }
        let tab = active.unwrap();
        let id = request_id();
        let cancel = Arc::default();
        let request = super::super::agent_page::Request {
            id,
            observation: None,
            version: tab.version,
            origin: target.tab.origin.clone(),
            top: tab.scroll(),
            operation: Operation::LocalSummary {
                document: target.document,
            },
        };
        if tab
            .commands
            .send(Command::AgentPage {
                request,
                cancel: Arc::clone(&cancel),
            })
            .is_ok()
        {
            panel.summary = Some(Summary {
                target,
                request: Some(id),
                reply: None,
                cancel,
                deadline: Instant::now() + Duration::from_secs(15),
            });
            panel.set_status("");
            panel.show_excerpt(crate::ui!("本文を読み取っています…", "Reading page text…"));
        } else {
            panel.set_status(crate::ui!(
                "本文を読み取れませんでした。",
                "Could not read page text."
            ));
        }
        0
    });
}

impl State {
    pub(in crate::desktop) fn sync_original_button(&mut self, index: usize) {
        let tab = &self.tabs[index];
        if let Some(panel) = self.agent.0.as_mut() {
            panel.validate_summary(Some(tab));
        }
        unsafe {
            if tab.translated && self.agent.1.is_none() {
                let button = action_button(crate::ui!(c"原文に戻す", c"Show original"));
                gtk_widget_set_no_show_all(button, 1);
                gtk_box_pack_start(self.tools, button, 0, 0, 0);
                connect(
                    button,
                    c"clicked",
                    restore_text as *const c_void,
                    self.callbacks,
                );
                gtk_widget_set_visible(button, 1);
                self.agent.1 = Some(button);
            } else if !tab.translated
                && let Some(button) = self.agent.1.take()
            {
                gtk_widget_destroy(button);
            }
        }
    }
}
