//! Workspaces reuse the persisted tab group. A split only reparents an
//! existing surface; the notebook keeps one slot per tab at all times.
use super::{Icon, State, ctext, gtk::*, tab_bar};

#[derive(Clone, Copy)]
pub(super) struct Split {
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
        let right = self.tabs.iter().find(|tab| tab.id == split.right).unwrap();
        let selected = self
            .tabs
            .iter()
            .position(|tab| tab.id == split.focused)
            .unwrap();
        unsafe {
            tab_bar::move_to(right.surface, right.tab_ui().slot, 1, 0);
            gtk_notebook_set_current_page(self.notebook, selected as i32);
            Icon::Split.set_button(self.tab_bar.split_button(), c"次のタブと分割表示");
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
        let next = (1..self.tabs.len())
            .map(|k| (index + k) % self.tabs.len())
            .find(|&other| self.same_workspace(index, other));
        let Some(other) = next else { return };
        if self.tabs[other].pending_restore || self.tabs[other].discarded {
            self.select_tab(other);
            self.select_tab(index);
        }
        self.tabs[other].discard_pending = None;
        let _ = self.tabs[other].commands.send(super::Command::Resume);
        let left = &self.tabs[index];
        let right = &self.tabs[other];
        unsafe {
            tab_bar::move_to(right.surface, left.tab_ui().slot, 1, 1);
            Icon::SplitActive.set_button(self.tab_bar.split_button(), c"分割表示を解除");
        }
        self.split = Some(Split {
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

    pub(super) fn cycle_workspace(&mut self) {
        let Some(index) = self.current() else { return };
        if !self.modules.tabs || !self.modules.workspaces {
            return;
        }
        let next = (1..self.tabs.len())
            .map(|k| (index + k) % self.tabs.len())
            .find(|&other| !self.same_workspace(index, other));
        if let Some(next) = next {
            self.select_tab(next);
        } else {
            // No other group yet. Start a named workspace without replacing the page.
            let before = self.tabs.len();
            self.create(String::new());
            if self.tabs.len() > before {
                let name = if self.tabs[index].organization.group.is_some() {
                    ""
                } else {
                    "作業用"
                };
                self.organize_tab(before, super::restore::Organization::new(false, name));
            }
        }
    }

    pub(super) fn refresh_workspace(&self, index: usize) {
        let group = self.tabs[index]
            .organization
            .group
            .as_deref()
            .unwrap_or("標準");
        let active = self.modules.tabs && self.modules.workspaces;
        unsafe {
            if active {
                let title = ctext(&format!("ワークスペースを切り替え（現在は「{group}」）"));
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
