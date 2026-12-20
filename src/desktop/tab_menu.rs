use std::ffi::{CStr, c_int, c_uint, c_void};

use super::{
    State, callback, connect, context_menu::copy_text, gtk::*, menu_ui::menu_item,
    restore::Organization, session::Action,
};

pub(super) struct Popup {
    pub widget: *mut Widget,
    tab: u64,
    group_name: *mut Widget,
}

pub(super) extern "C" fn press(
    selector: *mut Widget,
    event: *const GdkEvent,
    data: *mut c_void,
) -> c_int {
    let mut button: c_uint = 0;
    if unsafe { gdk_event_get_button(event, &mut button) } == 0 || button != 3 {
        return 0;
    }
    keyboard(selector, data)
}

pub(super) extern "C" fn keyboard(selector: *mut Widget, data: *mut c_void) -> c_int {
    callback(data, |state| {
        if !state.modules.tabs || !state.modules.tab_menu {
            return 0;
        }
        state.dismiss_context_menus();
        let Some(index) = state
            .tabs
            .iter()
            .position(|tab| tab.tab_ui().selector == selector)
        else {
            return 0;
        };
        let tab = &state.tabs[index];
        let tab_id = tab.id;
        unsafe {
            let widget = gtk_popover_new(selector);
            gtk_widget_set_name(widget, c"hayate-menu".as_ptr());
            let items = gtk_box_new(BOX_VERTICAL, 2);
            gtk_container_add(widget, items);
            type Handler = extern "C" fn(*mut Widget, *mut c_void);
            for (title, handler, enabled) in [
                (
                    crate::ui!("再読み込み", "Reload"),
                    reload as Handler,
                    state.modules.reload,
                ),
                (
                    crate::ui!("タブを複製", "Duplicate tab"),
                    duplicate as Handler,
                    true,
                ),
                (
                    crate::ui!("新しいウィンドウへ移動", "Move to new window"),
                    detach as Handler,
                    state.can_detach_tab(index),
                ),
                (
                    crate::ui!("背景タブを休止", "Suspend background tab"),
                    discard as Handler,
                    state.can_request_discard(index),
                ),
                (
                    if tab.organization.pinned {
                        crate::ui!("ピン留めを解除", "Unpin tab")
                    } else {
                        crate::ui!("タブをピン留め", "Pin tab")
                    },
                    pin as Handler,
                    state.modules.pin,
                ),
                (
                    crate::ui!("グループから外す", "Remove from group"),
                    ungroup as Handler,
                    tab.organization.group.is_some(),
                ),
                (
                    crate::ui!("タブのアドレスをコピー", "Copy tab address"),
                    copy as Handler,
                    super::library::Page::new(&tab.committed, &tab.title).is_some(),
                ),
                (
                    crate::ui!("タブを閉じる", "Close tab"),
                    close as Handler,
                    true,
                ),
                (
                    crate::ui!("他のタブを閉じる", "Close other tabs"),
                    close_others as Handler,
                    state.tabs.iter().enumerate().any(|(other, tab)| {
                        other != index
                            && !tab.organization.pinned
                            && state.same_workspace(index, other)
                    }),
                ),
                (
                    if state.tab_bar.position() == crate::browser::settings::TabBarPosition::Top {
                        crate::ui!("右側のタブを閉じる", "Close tabs to the right")
                    } else {
                        crate::ui!("下側のタブを閉じる", "Close tabs below")
                    },
                    close_right as Handler,
                    (index + 1..state.tabs.len()).any(|other| {
                        !state.tabs[other].organization.pinned && state.same_workspace(index, other)
                    }),
                ),
            ] {
                let item = menu_item(title);
                gtk_widget_set_sensitive(item, enabled.into());
                gtk_box_pack_start(items, item, 0, 0, 0);
                connect(item, c"clicked", handler as *const c_void, data);
            }
            let group_name = gtk_entry_new();
            entry_hint(group_name, crate::ui!(c"グループ名", c"Group name"));
            if let Some(group) = &tab.organization.group {
                gtk_entry_set_text(group_name, super::ctext(group).as_ptr());
            }
            gtk_box_pack_start(items, group_name, 0, 0, 0);
            connect(group_name, c"activate", set_group as *const c_void, data);
            let assign = menu_item(crate::ui!("グループに入れる", "Add to group"));
            gtk_box_pack_start(items, assign, 0, 0, 0);
            connect(assign, c"clicked", set_group as *const c_void, data);
            state.tab_popup = Some(Popup {
                widget,
                tab: tab_id,
                group_name,
            });
            gtk_widget_show_all(items);
            gtk_popover_popup(widget);
        }
        1
    })
}

fn with_tab(data: *mut c_void, action: impl FnOnce(&mut State, usize)) {
    callback(data, |state| {
        if let Some(tab) = state.tab_popup.as_ref().map(|popup| popup.tab) {
            state.dismiss_context_menus();
            if let Some(index) = state.tabs.iter().position(|item| item.id == tab) {
                action(state, index);
            }
        }
        0
    });
}

extern "C" fn pin(_: *mut Widget, data: *mut c_void) {
    with_tab(data, |state, index| {
        let pinned = !state.tabs[index].organization.pinned;
        state.organize_tab(index, Organization::new(pinned, ""));
    });
}

extern "C" fn ungroup(_: *mut Widget, data: *mut c_void) {
    with_tab(data, |state, index| {
        state.organize_tab(index, Organization::default())
    });
}

extern "C" fn set_group(_: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        let Some(popup) = &state.tab_popup else {
            return 0;
        };
        let tab_id = popup.tab;
        let name = unsafe { CStr::from_ptr(gtk_entry_get_text(popup.group_name)) };
        let organization = Organization::new(false, &name.to_string_lossy());
        if organization.group.is_some()
            && let Some(index) = state.tabs.iter().position(|tab| tab.id == tab_id)
        {
            state.dismiss_context_menus();
            state.organize_tab(index, organization);
        }
        0
    });
}

extern "C" fn discard(_: *mut Widget, data: *mut c_void) {
    with_tab(data, |state, index| state.request_discard(index, true));
}

extern "C" fn detach(_: *mut Widget, data: *mut c_void) {
    with_tab(data, |state, index| state.request_detach_tab(index));
}

extern "C" fn reload(_: *mut Widget, data: *mut c_void) {
    with_tab(data, |state, index| {
        state.select_tab(index);
        state.navigate(Action::Reload);
    });
}

extern "C" fn duplicate(_: *mut Widget, data: *mut c_void) {
    with_tab(data, State::duplicate_tab);
}

extern "C" fn copy(_: *mut Widget, data: *mut c_void) {
    with_tab(data, |state, index| {
        let tab = &state.tabs[index];
        if let Some(page) = super::library::Page::new(&tab.committed, &tab.title) {
            copy_text(tab.tab_ui().selector, &page.url);
        }
    });
}

extern "C" fn close(_: *mut Widget, data: *mut c_void) {
    with_tab(data, State::close_at);
}

extern "C" fn close_others(_: *mut Widget, data: *mut c_void) {
    with_tab(data, |state, index| {
        state.select_tab(index);
        close_siblings(state, index, 0);
    });
}

extern "C" fn close_right(_: *mut Widget, data: *mut c_void) {
    with_tab(data, |state, index| {
        close_siblings(state, index, index + 1);
    });
}

fn close_siblings(state: &mut State, index: usize, start: usize) {
    // Collect before closing, since removing a preceding tab shifts the source index.
    let targets = (start..state.tabs.len())
        .rev()
        .filter(|&other| {
            other != index
                && !state.tabs[other].organization.pinned
                && state.same_workspace(index, other)
        })
        .collect::<Vec<_>>();
    for other in targets {
        state.close_at(other);
    }
}
