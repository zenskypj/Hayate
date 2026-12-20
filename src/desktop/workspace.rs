//! Workspaces reuse the persisted tab group. A split reparents both
//! existing surfaces; the notebook keeps one slot per tab at all times.
use super::{
    Icon, State, callback, connect, ctext, dpi, gtk::*, menu_ui::menu_item, restore::Organization,
    tab_bar,
};
use std::{
    ffi::{CStr, c_void},
    ptr,
};

#[derive(Clone, Copy)]
pub(super) struct Split {
    paned: *mut Widget,
    left: u64,
    right: u64,
    pub(super) focused: u64,
}

impl Split {
    pub(super) fn contains(self, id: u64) -> bool {
        self.left == id || self.right == id
    }
}

impl State {
    pub(super) fn split_crosses_workspaces(&self) -> bool {
        let Some(split) = self.split else {
            return false;
        };
        let group = |id| {
            self.tabs
                .iter()
                .find(|tab| tab.id == id)
                .map(|tab| &tab.organization.group)
        };
        self.modules.workspaces && group(split.left) != group(split.right)
    }

    pub(super) fn end_split(&mut self) {
        let Some(split) = self.split.take() else {
            return;
        };
        let left = self.tabs.iter().find(|tab| tab.id == split.left).unwrap();
        let right = self.tabs.iter().find(|tab| tab.id == split.right).unwrap();
        let selected = self
            .tabs
            .iter()
            .position(|tab| tab.id == split.focused)
            .unwrap();
        unsafe {
            tab_bar::move_to(left.surface, left.tab_ui().slot, 1, 0);
            tab_bar::move_to(right.surface, right.tab_ui().slot, 1, 0);
            gtk_widget_destroy(split.paned);
            gtk_notebook_set_current_page(self.notebook, selected as i32);
            Icon::Split.set_button(
                self.tab_bar.split_button(),
                crate::ui!(c"分割表示するタブを選択", c"Choose a tab for split view"),
            );
        }
    }

    pub(super) fn toggle_split(&mut self) {
        if self.split.is_some() {
            self.end_split();
            self.update_chrome();
            return;
        }
        if !self.modules.tabs || !self.modules.split {
            return;
        }
        let Some(index) = self.current() else { return };
        let mut popup = Popup::new(
            self.tab_bar.split_button(),
            crate::ui!("右側に表示するタブ", "Choose a tab for the right side"),
        );
        for (i, tab) in self.tabs.iter().enumerate() {
            if i != index && self.same_workspace(index, i) {
                let title = if tab.title.is_empty() {
                    crate::ui!("新しいタブ", "New tab")
                } else {
                    &tab.title
                };
                let label = format!("{}  ·  {title}", i + 1);
                popup.row(&label, &tab.address, Choice::Split(tab.id), self.callbacks);
            }
        }
        self.show_picker(popup);
    }

    fn split_with(&mut self, index: usize, other: usize) {
        if index == other
            || !self.same_workspace(index, other)
            || !self.modules.split
            || !self.modules.tabs
        {
            return;
        }
        if self.tabs[other].pending_restore || self.tabs[other].discarded {
            self.select_tab(other);
            self.select_tab(index);
        }
        self.tabs[other].discard_pending = None;
        let _ = self.tabs[other].commands.send(super::Command::Resume);
        let left = &self.tabs[index];
        let right = &self.tabs[other];
        let paned = unsafe {
            let slot = left.tab_ui().slot;
            let width = gtk_widget_get_allocated_width(slot);
            let paned = gtk_paned_new(BOX_HORIZONTAL);
            gtk_paned_set_wide_handle(paned, 1);
            gtk_box_pack_start(slot, paned, 1, 1, 0);
            for (tab, pack) in [
                (left, gtk_paned_pack1 as unsafe extern "C" fn(_, _, _, _)),
                (right, gtk_paned_pack2),
            ] {
                let hold = g_object_ref(tab.surface.cast());
                gtk_container_remove(tab.tab_ui().slot, tab.surface);
                pack(paned, tab.surface, 1, 0);
                g_object_unref(hold);
            }
            if width > 1 {
                gtk_paned_set_position(paned, width / 2);
            }
            gtk_widget_set_visible(paned, 1);
            Icon::SplitActive.set_button(
                self.tab_bar.split_button(),
                crate::ui!(c"分割表示を解除", c"Exit split view"),
            );
            paned
        };
        self.split = Some(Split {
            paned,
            left: left.id,
            right: right.id,
            focused: left.id,
        });
        self.update_chrome();
    }

    pub(super) fn same_workspace(&self, first: usize, second: usize) -> bool {
        !self.modules.workspaces
            || !self.modules.tabs
            || self.tabs[first].organization.group == self.tabs[second].organization.group
    }

    pub(super) fn open_workspaces(&mut self) {
        let Some(index) = self.current() else { return };
        if !self.modules.tabs || !self.modules.workspaces {
            return;
        }
        let mut popup = Popup::new(
            self.tab_bar.workspace_button(),
            crate::ui!("ワークスペース", "Workspaces"),
        );
        let current = &self.tabs[index].organization.group;
        let mut groups = vec![None];
        for tab in &self.tabs {
            let group = tab.organization.group.as_deref();
            if !groups.contains(&group) {
                groups.push(group);
            }
        }
        for group in groups {
            let count = self
                .tabs
                .iter()
                .filter(|t| t.organization.group.as_deref() == group)
                .count();
            let active = current.as_deref() == group;
            let name = match group {
                None => crate::ui!("標準", "Default"),
                Some(name) if name == crate::ui!("標準", "Default") => {
                    crate::ui!("標準（グループ）", "Default (group)")
                }
                Some(name) => name,
            };
            let label = crate::ui_format!(
                "{}{}  ·  {} タブ",
                "{}{} · Tabs: {}",
                if active { "✓  " } else { "" },
                name,
                count
            );
            let row = popup.row(
                &label,
                "",
                Choice::Switch(group.map(str::to_owned)),
                self.callbacks,
            );
            unsafe { gtk_widget_set_sensitive(row, (!active).into()) };
        }
        popup.add_editor(current.is_some(), self.callbacks);
        self.show_picker(popup);
    }

    fn show_picker(&mut self, popup: Popup) {
        self.dismiss_context_menus();
        unsafe {
            gtk_widget_show_all(popup.body);
            gtk_popover_popup(popup.widget);
        }
        self.workspace_popup = Some(popup);
    }

    fn switch_workspace(&mut self, group: Option<String>) {
        let matches = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(_, t)| t.organization.group == group);
        if let Some((index, _)) = matches.max_by_key(|(_, t)| t.last_active) {
            self.select_tab(index);
        } else {
            let before = self.tabs.len();
            self.create(String::new());
            if self.tabs.len() > before {
                self.organize_tab(
                    before,
                    Organization {
                        pinned: false,
                        group,
                    },
                );
            }
        }
    }

    fn rename_workspace(&mut self, name: String) {
        let Some(index) = self.current() else { return };
        let Some(old) = self.tabs[index].organization.group.clone() else {
            return;
        };
        for tab in &mut self.tabs {
            if tab.organization.group.as_ref() == Some(&old) {
                tab.organization.group = Some(name.clone());
                tab.update_tab_label();
            }
        }
        self.shown_tab = None;
        self.update_chrome();
        self.save_session();
    }

    pub(super) fn refresh_workspace(&self, index: usize) {
        let group = self.tabs[index]
            .organization
            .group
            .as_deref()
            .unwrap_or(crate::ui!("標準", "Default"));
        let active = self.modules.tabs && self.modules.workspaces;
        unsafe {
            if active {
                let title = ctext(&crate::ui_format!(
                    "ワークスペースを切り替え（現在は「{group}」）",
                    "Switch workspace (current: {group})"
                ));
                gtk_widget_set_tooltip_text(self.tab_bar.workspace_button(), title.as_ptr());
                atk_object_set_name(
                    gtk_widget_get_accessible(self.tab_bar.workspace_button()),
                    title.as_ptr(),
                );
            }
            let mut count = 0;
            for (i, tab) in self.tabs.iter().enumerate() {
                let visible = self.same_workspace(index, i);
                count += usize::from(visible);
                gtk_widget_set_visible(tab.tab_ui().header, visible.into());
            }
            gtk_widget_set_sensitive(self.tab_bar.split_button(), (count > 1).into());
        }
    }
}

#[derive(Clone)]
enum Choice {
    Split(u64),
    Switch(Option<String>),
    Create,
    Rename,
}

pub(super) struct Popup {
    pub(super) widget: *mut Widget,
    body: *mut Widget,
    rows: *mut Widget,
    actions: Vec<(*mut Widget, Choice)>,
    editor: Option<(*mut Widget, *mut Widget)>,
}

impl Popup {
    fn new(anchor: *mut Widget, heading: &str) -> Self {
        unsafe {
            let widget = gtk_popover_new(anchor);
            gtk_widget_set_name(widget, c"hayate-menu".as_ptr());
            gtk_popover_set_position(widget, 3);
            let body = gtk_box_new(BOX_VERTICAL, 6);
            gtk_container_add(widget, body);
            let title = gtk_label_new(ctext(heading).as_ptr());
            gtk_widget_set_margin_top(title, 6);
            gtk_box_pack_start(body, title, 0, 0, 0);
            let scroll = gtk_scrolled_window_new(ptr::null_mut(), ptr::null_mut());
            gtk_scrolled_window_set_policy(scroll, POLICY_NEVER, POLICY_AUTOMATIC);
            gtk_scrolled_window_set_propagate_natural_height(scroll, 1);
            gtk_scrolled_window_set_max_content_height(scroll, dpi::px(300));
            gtk_widget_set_size_request(scroll, dpi::px(290), -1);
            gtk_box_pack_start(body, scroll, 1, 1, 0);
            let rows = gtk_box_new(BOX_VERTICAL, 2);
            gtk_container_add(scroll, rows);
            Self {
                widget,
                body,
                rows,
                actions: Vec::new(),
                editor: None,
            }
        }
    }

    fn row(
        &mut self,
        title: &str,
        address: &str,
        choice: Choice,
        data: *mut c_void,
    ) -> *mut Widget {
        unsafe {
            let button = gtk_button_new();
            super::style_class(button, c"hayate-menu-item");
            let content = gtk_box_new(BOX_VERTICAL, 1);
            gtk_container_add(button, content);
            for text in [title, address].into_iter().filter(|s| !s.is_empty()) {
                let label = gtk_label_new(ctext(text).as_ptr());
                gtk_label_set_xalign(label, 0.);
                gtk_label_set_ellipsize(label, 3);
                gtk_label_set_max_width_chars(label, 36);
                gtk_widget_set_tooltip_text(label, ctext(text).as_ptr());
                gtk_box_pack_start(content, label, 0, 0, 0);
            }
            gtk_box_pack_start(self.rows, button, 0, 0, 0);
            connect(button, c"clicked", choose as *const c_void, data);
            self.actions.push((button, choice));
            button
        }
    }

    fn add_editor(&mut self, named: bool, data: *mut c_void) {
        unsafe {
            let entry = gtk_entry_new();
            gtk_entry_set_max_length(entry, 40);
            entry_hint(
                entry,
                crate::ui!(
                    c"新しい名前（40文字まで）",
                    c"New name (up to 40 characters)"
                ),
            );
            gtk_box_pack_start(self.body, entry, 0, 0, 0);
            connect(entry, c"activate", choose as *const c_void, data);
            self.actions.push((entry, Choice::Create));
            let buttons = gtk_box_new(BOX_HORIZONTAL, 4);
            gtk_box_pack_start(self.body, buttons, 0, 0, 0);
            for (text, choice) in [
                (crate::ui!("新規作成", "Create"), Choice::Create),
                (
                    crate::ui!("現在の名前を変更", "Rename current"),
                    Choice::Rename,
                ),
            ] {
                if !named && matches!(choice, Choice::Rename) {
                    continue;
                }
                let button = menu_item(text);
                gtk_box_pack_start(buttons, button, 1, 1, 0);
                connect(button, c"clicked", choose as *const c_void, data);
                self.actions.push((button, choice));
            }
            let error = gtk_label_new(c"".as_ptr());
            gtk_widget_set_no_show_all(error, 1);
            gtk_box_pack_start(self.body, error, 0, 0, 0);
            self.editor = Some((entry, error));
        }
    }
}

extern "C" fn choose(button: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        let Some(popup) = &state.workspace_popup else {
            return 0;
        };
        let Some((_, choice)) = popup.actions.iter().find(|(item, _)| *item == button) else {
            return 0;
        };
        match choice.clone() {
            Choice::Split(id) => {
                state.dismiss_context_menus();
                if let Some(index) = state.current()
                    && let Some(other) = state.tabs.iter().position(|tab| tab.id == id)
                {
                    state.split_with(index, other);
                }
            }
            Choice::Switch(group) => {
                state.dismiss_context_menus();
                state.switch_workspace(group);
            }
            action => {
                let Some((entry, error)) = popup.editor else {
                    return 0;
                };
                let input = unsafe { CStr::from_ptr(gtk_entry_get_text(entry)) };
                let name = match workspace_name(
                    &input.to_string_lossy(),
                    state
                        .tabs
                        .iter()
                        .filter_map(|t| t.organization.group.as_deref()),
                ) {
                    Ok(name) => name,
                    Err(message) => {
                        unsafe {
                            gtk_label_set_text(error, message.as_ptr());
                            gtk_widget_set_visible(error, 1);
                            gtk_widget_grab_focus(entry);
                        }
                        return 0;
                    }
                };
                state.dismiss_context_menus();
                if matches!(action, Choice::Rename) {
                    state.rename_workspace(name);
                } else {
                    state.switch_workspace(Some(name));
                }
            }
        }
        0
    });
}

fn workspace_name<'a>(
    input: &str,
    mut existing: impl Iterator<Item = &'a str>,
) -> Result<String, &'static CStr> {
    let name = Organization::new(false, input)
        .group
        .ok_or(crate::ui!(c"名前を入力してください", c"Enter a name"))?;
    if name == crate::ui!("標準", "Default") {
        Err(crate::ui!(
            c"「標準」は予約済みです",
            c"“Default” is reserved"
        ))
    } else if existing.any(|group| group == name) {
        Err(crate::ui!(
            c"同じ名前が既にあります",
            c"Name already in use"
        ))
    } else {
        Ok(name)
    }
}

#[test]
fn workspace_names_follow_saved_group_rules() {
    let validate = |input: &str| workspace_name(input, ["仕事 資料", "研究"].into_iter());
    assert_eq!(validate("  旅行　 計画 ").unwrap(), "旅行 計画");
    for invalid in ["  ", " 標準 ", "仕事　資料", "研究"] {
        assert!(validate(invalid).is_err());
    }
}
