use std::ffi::{c_int, c_uint, c_void};

use super::{
    State, callback, connect, context_menu::copy_text, gtk::*, menu_ui::menu_item,
    restore::SavedTab, session::Action,
};

pub(super) struct Popup {
    pub widget: *mut Widget,
    tab: u64,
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
    callback(data, |state| {
        state.dismiss_context_menus();
        let Some(index) = state.tabs.iter().position(|tab| tab.selector == selector) else {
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
                ("再読み込み", reload as Handler, true),
                ("タブを複製", duplicate as Handler, true),
                (
                    "タブのアドレスをコピー",
                    copy as Handler,
                    super::library::Page::new(&tab.committed, &tab.title).is_some(),
                ),
                ("タブを閉じる", close as Handler, true),
                (
                    "他のタブを閉じる",
                    close_others as Handler,
                    state.tabs.len() > 1,
                ),
                (
                    if state.tab_bar.position() == crate::browser::settings::TabBarPosition::Top {
                        "右側のタブを閉じる"
                    } else {
                        "下側のタブを閉じる"
                    },
                    close_right as Handler,
                    index + 1 < state.tabs.len(),
                ),
            ] {
                let item = menu_item(title);
                gtk_widget_set_sensitive(item, enabled.into());
                gtk_box_pack_start(items, item, 0, 0, 0);
                connect(item, c"clicked", handler as *const c_void, data);
            }
            state.tab_popup = Some(Popup {
                widget,
                tab: tab_id,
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

extern "C" fn reload(_: *mut Widget, data: *mut c_void) {
    with_tab(data, |state, index| {
        state.select_tab(index);
        state.navigate(Action::Reload);
    });
}

extern "C" fn duplicate(_: *mut Widget, data: *mut c_void) {
    with_tab(data, |state, index| {
        let source = &state.tabs[index];
        let tab = SavedTab::closed(&source.committed, source.zoom, source.target_scroll());
        let before = state.tabs.len();
        state.create_tab(tab.address, tab.zoom, Some(tab.scroll));
        if state.tabs.len() > before && index + 1 < before {
            let duplicate = state.tabs.pop().unwrap();
            unsafe {
                gtk_notebook_reorder_child(state.notebook, duplicate.surface, (index + 1) as c_int);
                gtk_box_reorder_child(state.tab_bar.strip, duplicate.header, (index + 1) as c_int);
            }
            state.tabs.insert(index + 1, duplicate);
            state.select_tab(index + 1);
            state.save_session();
        }
    });
}

extern "C" fn copy(_: *mut Widget, data: *mut c_void) {
    with_tab(data, |state, index| {
        let tab = &state.tabs[index];
        if let Some(page) = super::library::Page::new(&tab.committed, &tab.title) {
            copy_text(tab.selector, &page.url);
        }
    });
}

extern "C" fn close(_: *mut Widget, data: *mut c_void) {
    with_tab(data, State::close_at);
}

extern "C" fn close_others(_: *mut Widget, data: *mut c_void) {
    with_tab(data, |state, index| {
        state.select_tab(index);
        for other in (0..state.tabs.len()).rev().filter(|&other| other != index) {
            state.close_at(other);
        }
    });
}

extern "C" fn close_right(_: *mut Widget, data: *mut c_void) {
    with_tab(data, |state, index| {
        for other in ((index + 1)..state.tabs.len()).rev() {
            state.close_at(other);
        }
    });
}
