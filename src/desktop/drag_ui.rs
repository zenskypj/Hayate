//! Native URI drag sources and drop targets for browser chrome.

use std::{
    ffi::{c_char, c_int, c_uint, c_void},
    ptr,
};

use url::Url;

use super::{MAX_TABS, callback, connect, ctext, gtk::*, library::Page, read_c_string};

const COPY: c_uint = 1 << 1;
const BUTTON1: c_uint = 1 << 8;
const DEST_DEFAULT_ALL: c_uint = 7;
const TAB_TARGET_INFO: c_uint = 1;

#[repr(C)]
struct TabTarget {
    name: *const c_char,
    flags: c_uint,
    info: c_uint,
}

const TAB_TARGET: TabTarget = TabTarget {
    name: c"application/x-hayate-tab".as_ptr(),
    flags: 1, // GTK_TARGET_SAME_APP
    info: TAB_TARGET_INFO,
};

pub(super) unsafe fn connect_page(canvas: *mut Widget, data: *mut c_void) {
    unsafe {
        connect(canvas, c"drag-data-get", page_uri as *const c_void, data);
        connect(canvas, c"drag-end", end_page_drag as *const c_void, data);
    }
}

pub(super) fn start_page_drag(
    canvas: *mut Widget,
    event: *const GdkEvent,
    point: (f64, f64),
) -> bool {
    unsafe {
        let targets = gtk_target_list_new(ptr::null(), 0);
        gtk_target_list_add_uri_targets(targets, 0);
        let drag = gtk_drag_begin_with_coordinates(
            canvas,
            targets,
            COPY,
            1,
            event,
            point.0 as c_int,
            point.1 as c_int,
        );
        gtk_target_list_unref(targets);
        !drag.is_null()
    }
}

pub(super) unsafe fn connect_bookmark(widget: *mut Widget, data: *mut c_void) {
    unsafe {
        gtk_drag_source_set(widget, BUTTON1, ptr::null(), 0, COPY);
        gtk_drag_source_add_uri_targets(widget);
        connect(
            widget,
            c"drag-data-get",
            bookmark_uri as *const c_void,
            data,
        );
        connect_bar(widget, data);
    }
}

pub(super) unsafe fn connect_bar(widget: *mut Widget, data: *mut c_void) {
    unsafe { connect_destination(widget, drop_bookmarks as *const c_void, data) }
}

pub(super) unsafe fn connect_tabs(widget: *mut Widget, data: *mut c_void) {
    unsafe {
        let target = TAB_TARGET;
        gtk_drag_dest_set(
            widget,
            DEST_DEFAULT_ALL,
            (&raw const target).cast(),
            1,
            COPY,
        );
        gtk_drag_dest_add_uri_targets(widget);
        connect(
            widget,
            c"drag-data-received",
            drop_tabs as *const c_void,
            data,
        );
    }
}

pub(super) unsafe fn connect_tab(widget: *mut Widget, data: *mut c_void) {
    unsafe {
        let target = TAB_TARGET;
        gtk_drag_source_set(widget, BUTTON1, (&raw const target).cast(), 1, COPY);
        connect(
            widget,
            c"drag-data-get",
            tab_drag_data as *const c_void,
            data,
        );
    }
}

extern "C" fn tab_drag_data(
    _: *mut Widget,
    _: *mut c_void,
    selection: *mut c_void,
    _: c_uint,
    _: c_uint,
    _: *mut c_void,
) {
    // The receiver identifies the source widget itself. No address or tab ID
    // has to be shared through the desktop drag payload.
    unsafe {
        gtk_selection_data_set(
            selection,
            gtk_selection_data_get_target(selection),
            8,
            b"t".as_ptr(),
            1,
        )
    }
}

unsafe fn connect_destination(widget: *mut Widget, handler: *const c_void, data: *mut c_void) {
    unsafe {
        gtk_drag_dest_set(widget, DEST_DEFAULT_ALL, ptr::null(), 0, COPY);
        gtk_drag_dest_add_uri_targets(widget);
        connect(widget, c"drag-data-received", handler, data);
    }
}

fn offer_uri(selection: *mut c_void, uri: &str) {
    let uri = ctext(uri);
    let mut uris = [uri.as_ptr().cast_mut(), ptr::null_mut()];
    unsafe { gtk_selection_data_set_uris(selection, uris.as_mut_ptr()) };
}

unsafe fn dropped_uris(selection: *mut c_void) -> Vec<Url> {
    let addresses = unsafe { gtk_selection_data_get_uris(selection) };
    if addresses.is_null() {
        return Vec::new();
    }
    let mut urls = Vec::new();
    for index in 0..MAX_TABS {
        let address = unsafe { *addresses.add(index) };
        if address.is_null() {
            break;
        }
        let address = unsafe { read_c_string(address) };
        if address.len() <= 8192
            && let Ok(url) = Url::parse(&address)
            && matches!(url.scheme(), "http" | "https")
        {
            urls.push(url);
        }
    }
    unsafe { g_strfreev(addresses) };
    urls
}

extern "C" fn page_uri(
    widget: *mut Widget,
    _: *mut c_void,
    selection: *mut c_void,
    _: c_uint,
    _: c_uint,
    data: *mut c_void,
) {
    callback(data, |state| {
        if let Some(uri) = state
            .tabs
            .iter()
            .find(|tab| tab.canvas == widget)
            .and_then(|tab| tab.drag_uri.as_deref())
        {
            offer_uri(selection, uri);
        }
        0
    });
}

extern "C" fn end_page_drag(widget: *mut Widget, _: *mut c_void, data: *mut c_void) {
    callback(data, |state| {
        if let Some(tab) = state.tabs.iter_mut().find(|tab| tab.canvas == widget) {
            tab.drag_uri = None;
        }
        0
    });
}

extern "C" fn bookmark_uri(
    widget: *mut Widget,
    _: *mut c_void,
    selection: *mut c_void,
    _: c_uint,
    _: c_uint,
    data: *mut c_void,
) {
    callback(data, |state| {
        if let Some(uri) = state.library_widgets.bookmark_url(widget) {
            offer_uri(selection, uri);
        }
        0
    });
}

extern "C" fn drop_tabs(
    widget: *mut Widget,
    context: *mut c_void,
    x: c_int,
    y: c_int,
    selection: *mut c_void,
    info: c_uint,
    time: c_uint,
    data: *mut c_void,
) {
    let accepted = callback(data, |state| {
        if info == TAB_TARGET_INFO {
            if !state.modules.tabs {
                return 0;
            }
            let source = unsafe { gtk_drag_get_source_widget(context) };
            let Some(index) = state
                .tabs
                .iter()
                .position(|tab| tab.tab_ui().selector == source)
            else {
                return 0;
            };
            let vertical =
                state.tab_bar.position() != crate::browser::settings::TabBarPosition::Top;
            let point = if vertical { y } else { x };
            let target = state
                .tabs
                .iter()
                .enumerate()
                .find_map(|(index, tab)| unsafe {
                    let (mut left, mut top) = (0, 0);
                    if gtk_widget_translate_coordinates(
                        tab.tab_ui().header,
                        widget,
                        0,
                        0,
                        &mut left,
                        &mut top,
                    ) == 0
                    {
                        return None;
                    }
                    let (start, length) = if vertical {
                        (top, gtk_widget_get_allocated_height(tab.tab_ui().header))
                    } else {
                        (left, gtk_widget_get_allocated_width(tab.tab_ui().header))
                    };
                    (point < start + length).then_some((index, point >= start + length / 2))
                })
                .unwrap_or((state.tabs.len() - 1, true));
            return state.drop_reordered_tab(index, target.0, target.1).into();
        }
        let urls = unsafe { dropped_uris(selection) };
        let before = state.tabs.len();
        for url in urls.into_iter().take(MAX_TABS.saturating_sub(before)) {
            state.create(url.into());
        }
        (state.tabs.len() > before).into()
    });
    unsafe { gtk_drag_finish(context, accepted, 0, time) };
}

extern "C" fn drop_bookmarks(
    widget: *mut Widget,
    context: *mut c_void,
    x: c_int,
    _: c_int,
    selection: *mut c_void,
    _: c_uint,
    time: c_uint,
    data: *mut c_void,
) {
    let accepted = callback(data, |state| {
        let source = unsafe { gtk_drag_get_source_widget(context) };
        if let (Some(source), Some(target)) = (
            state.library_widgets.bookmark_url(source),
            state.library_widgets.bookmark_url(widget),
        ) {
            let after = x >= unsafe { gtk_widget_get_allocated_width(widget) } / 2;
            if state.library.move_bookmark(source, target, after).is_ok() {
                state.bookmarks_dirty = true;
                return 1;
            }
            return 0;
        }
        let pages: Vec<_> = unsafe { dropped_uris(selection) }
            .iter()
            .filter_map(|url| Page::new(url.as_str(), ""))
            .collect();
        if pages.is_empty() || state.library.bookmark_pages(&pages).is_err() {
            return 0;
        }
        state.bookmarks_dirty = true;
        1
    });
    unsafe { gtk_drag_finish(context, accepted, 0, time) };
}
