//! A browser-side snapshot of the currently managed page workers.

use std::{ffi::c_void, ptr};

use super::{State, callback, ctext, gtk::*, modal::Dialog, session::Action};

#[derive(Clone, Copy)]
enum ActionKind {
    Reload,
    Suspend,
}

struct RowAction {
    tab: u64,
    action: ActionKind,
    state: *mut c_void,
}

impl State {
    pub(super) fn open_task_manager(&mut self) {
        if !self.modules.task_manager {
            return;
        }
        self.dismiss_popovers();
        let dialog = Dialog::new(
            self.window,
            crate::ui!(c"タスクマネージャー", c"Task manager"),
        );
        unsafe {
            gtk_window_set_default_size(
                dialog.widget,
                crate::desktop::dpi::px(640),
                crate::desktop::dpi::px(410),
            );
            let scroll = gtk_scrolled_window_new(ptr::null_mut(), ptr::null_mut());
            gtk_scrolled_window_set_policy(scroll, POLICY_NEVER, POLICY_AUTOMATIC);
            let rows = gtk_box_new(BOX_VERTICAL, 6);
            gtk_container_add(scroll, rows);
            gtk_box_pack_start(dialog.content, scroll, 1, 1, 0);
            for (index, tab) in self.tabs.iter().enumerate() {
                let row = gtk_box_new(BOX_HORIZONTAL, 8);
                gtk_widget_set_margin_start(row, 12);
                gtk_widget_set_margin_end(row, 12);
                let details = gtk_box_new(BOX_VERTICAL, 2);
                let title = gtk_label_new(ctext(&tab.title).as_ptr());
                gtk_label_set_xalign(title, 0.0);
                gtk_label_set_ellipsize(title, 3);
                let live = tab.engine_online && !tab.commands.is_closed() && !tab.discarded;
                let status = if let Some(engine) = tab.engine.as_ref().filter(|_| live) {
                    let pid = engine.pid();
                    let rss = resident_memory(pid).map_or_else(String::new, |size| {
                        crate::ui_format!(
                            " · メモリ {:.1} MiB",
                            " · Memory: {:.1} MiB",
                            size as f64 / 1024.0
                        )
                    });
                    format!("PID {pid}{rss}")
                } else if tab.discarded {
                    crate::ui!("休止中", "Suspended").into()
                } else {
                    crate::ui!("ページ処理プロセスなし", "No page process").into()
                };
                let status = gtk_label_new(ctext(&status).as_ptr());
                gtk_label_set_xalign(status, 0.0);
                gtk_box_pack_start(details, title, 0, 0, 0);
                gtk_box_pack_start(details, status, 0, 0, 0);
                gtk_box_pack_start(row, details, 1, 1, 0);
                for (text, action, sensitive) in [
                    (
                        crate::ui!(c"再読み込み", c"Reload"),
                        ActionKind::Reload,
                        true,
                    ),
                    (
                        crate::ui!(c"休止", c"Suspend"),
                        ActionKind::Suspend,
                        self.can_request_discard(index),
                    ),
                ] {
                    let button = action_button(text);
                    gtk_widget_set_sensitive(button, i32::from(sensitive));
                    let data = Box::into_raw(Box::new(RowAction {
                        tab: tab.id,
                        action,
                        state: self.callbacks,
                    }));
                    g_signal_connect_data(
                        button,
                        c"clicked".as_ptr(),
                        operate as *const c_void,
                        data.cast(),
                        Some(release_action),
                        0,
                    );
                    gtk_box_pack_start(row, button, 0, 0, 0);
                }
                gtk_box_pack_start(rows, row, 0, 0, 4);
            }
            dialog.button(crate::ui!(c"閉じる", c"Close"), -6);
            dialog.on_response(close, ptr::null_mut());
            gtk_window_set_destroy_with_parent(dialog.widget, 1);
            gtk_widget_show_all(dialog.widget);
        }
    }
}

fn resident_memory(pid: u32) -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
        status.lines().find_map(|line| {
            line.strip_prefix("VmRSS:")?
                .split_whitespace()
                .next()?
                .parse()
                .ok()
        })
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = pid;
        None
    }
}

unsafe extern "C" fn release_action(data: *mut c_void, _: *mut c_void) {
    unsafe { drop(Box::from_raw(data.cast::<RowAction>())) };
}

extern "C" fn close(widget: *mut Widget, _: i32, _: *mut c_void) {
    unsafe { gtk_widget_destroy(widget) };
}

extern "C" fn operate(button: *mut Widget, data: *mut c_void) {
    let action = unsafe { &*data.cast::<RowAction>() };
    let (tab, kind, state) = (action.tab, action.action, action.state);
    callback(state, |state| {
        unsafe { gtk_widget_destroy(gtk_widget_get_toplevel(button)) };
        if let Some(index) = state.tabs.iter().position(|item| item.id == tab) {
            match kind {
                ActionKind::Reload => {
                    let was_discarded = state.tabs[index].discarded;
                    state.select_tab(index);
                    if !was_discarded {
                        state.navigate(Action::Reload);
                    }
                }
                ActionKind::Suspend => state.request_discard(index, true),
            }
        }
        0
    });
}
