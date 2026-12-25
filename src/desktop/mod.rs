//! Native GTK window. Each tab owns a worker and communicates with GTK through channels.

mod agent_browser;
mod agent_cli;
mod agent_client;
mod agent_oauth;
mod agent_page;
mod agent_ui;
mod autoscroll;
mod console;
mod context_menu;
mod data_ui;
mod download_ui;
pub(crate) mod dpi;
mod drag_ui;
mod engine;
mod extension_ui;
mod file_ui;
mod find;
mod find_ui;
mod gtk;
mod icon;
mod library;
mod library_ui;
mod local_file;
mod menu_ui;
mod modal;
mod modules;
mod page_input;
mod password_device;
mod password_import;
mod password_ui;
mod password_vault;
mod profile;
mod restore;
mod select_ui;
mod session;
pub use session::navigation_benchmark::benchmark_navigation;
mod site_ui;
mod tab_bar;
mod tab_menu;
mod tab_search;
mod tabs;
mod task_ui;
mod translation;
mod updates;
mod workspace;

use std::{
    cell::{Cell, RefCell},
    ffi::{CStr, CString, c_int, c_uint, c_void},
    panic::{AssertUnwindSafe, catch_unwind},
    ptr,
    rc::{Rc, Weak},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use crate::{
    browser::settings::{BookmarksBar, Settings, Theme},
    css::Viewport,
    html::NodeId,
    js::{EnterKey, PointerClick},
    layout::Rect,
    raster::{Thumbnail, Tile},
};
use gtk::*;
use icon::Icon;
use session::{Action, Command, ConnectionSecurity, Editor, EditorKind, View};

const MAX_TABS: usize = 256;
const ZOOM_LEVELS: [u16; 12] = [50, 67, 80, 90, 100, 110, 125, 150, 175, 200, 250, 300];

struct NativeEditor {
    id: NodeId,
    widget: *mut Widget,
    source: *mut Widget,
    kind: NativeControl,
    rect: Rect,
    credential_field: Option<session::CredentialField>,
    credential_has_login: bool,
}

enum NativeControl {
    Entry,
    Textarea,
    Dropdown(select_ui::Picker),
}

const STARTUP_PARALLELISM: usize = 4;

struct Tab {
    callback_target: Box<CallbackTarget>,
    id: u64,
    organization: restore::Organization,
    last_active: Instant,
    discarded: bool,
    pending_restore: bool,
    // A URL supplied at startup must load even if its tab is never selected.
    queued_open: bool,
    discard_pending: Option<DiscardRequest>,
    connection_security: ConnectionSecurity,
    permission_document: u64,
    expanded_media: bool,
    rtc_host: Option<(u64, u64, crate::browser::rtc_document::Document)>,
    rtc_activation: Option<(u64, std::time::Instant)>,
    surface: *mut Widget,
    adjustment: *mut Adjustment,
    scrollbar: *mut Widget,
    horizontal_bar: *mut Widget,
    horizontal_adjustment: *mut Adjustment,
    canvas: *mut Widget,
    overlay: *mut Widget,
    editor: Option<NativeEditor>,
    input: page_input::Input,
    ui: Option<tabs::PageWidgets>,
    icon_rgba: Option<Vec<u8>>,
    discarded_thumbnail: Option<Thumbnail>,
    preview_popover: *mut Widget,
    settings_changed: bool,
    settings_dialog_open: bool,
    title_width: (c_int, c_int),
    commands: engine::Tab,
    views: mpsc::Receiver<engine::Update>,
    engine: Option<engine::Client>,
    console: Option<Box<console::Panel>>,
    title: String,
    address: String,
    committed: String,
    local_grant: Option<url::Url>,
    displayed_address: String,
    pending_destination: bool,
    traversing: bool,
    home: bool,
    show_home_sites: bool,
    site: Option<String>,
    status: String,
    version: u64,
    back: bool,
    forward: bool,
    viewport: Viewport,
    zoom: u16,
    rendered_zoom: u16,
    rendered_viewport: Option<Viewport>,
    rendered_document: (u64, u64),
    layout_generation: u64,
    page_height: Option<f64>,
    page_width: f64,
    user_scroll: [bool; 2],
    scroll_regions: Vec<(Rect, [bool; 2])>,
    autoscroll: Option<autoscroll::Autoscroll>,
    reported_viewport_offset: Cell<Option<(u64, [f64; 2])>>,
    page_background: crate::css::Color,
    tile: Option<Tile>,
    tile_zoom: u16,
    tile_left: f64,
    paint_left: f64,
    slow_script: u64,
    refresh_period: u64,
    paint_pending: bool,
    paint_dpi: i32,
    paint_sequence: u64,
    first_paint_sequence: u64,
    displayed_paint_sequence: u64,
    paint_key: Option<(i32, i32, u16, u64)>,
    engine_online: bool,
    cancel: Option<Arc<AtomicBool>>,
    translated: bool,
    loading: bool,
    jump: Option<f64>,
    jump_left: Option<f64>,
    initial_scroll_delta: f64,
    restored_scroll: Option<f64>,
    hovered_link: Option<String>,
    cursor: Option<String>,
    find: find::Result,
    selection: find::TextSelection,
    press: Option<PrimaryPress>,
    drag_uri: Option<String>,
    passwords_enabled: bool,
    credential_draft: Option<password_ui::Draft>,
}

struct DiscardRequest {
    version: u64,
    manual: bool,
}

struct PrimaryPress {
    point: (f64, f64),
    input: PointerClick,
    dragged: bool,
    multiple: bool,
    document_point: (f64, f64),
    uri: Option<String>,
}

fn paint_region(width: i32, height: i32, scroll: f64, page: f64) -> Option<(f64, i32)> {
    if width <= 1 || height <= 1 || !scroll.is_finite() || scroll < 0.0 {
        return None;
    }
    let max_height = (crate::raster::MAX_TILE_PIXELS / width as usize) as i32;
    if height > max_height {
        return None;
    }
    // Short pages cannot scroll into the speculative rows.
    if scroll == 0.0 && page <= f64::from(height) {
        return Some((0.0, height));
    }
    // Limit extra rows to 16 MiB, including on very wide displays.
    let margin = (height / 2)
        .min((max_height - height) / 2)
        .min((16 * 1024 * 1024) / 8 / width);
    if margin == 0 {
        return Some((scroll, height));
    }
    let step = f64::from(margin);
    // Keep at least half a step buffered in both directions at tile boundaries.
    let top = ((scroll / step).round() * step - step).max(0.0);
    // A tile cannot be scrolled past the last row of the document. Anchor
    // the last tile there so small scrolls reuse the same pixels. During a
    // reflow, the reported page may temporarily precede the current viewport.
    let buffered = height + 2 * margin;
    if page.is_finite() && scroll + f64::from(height) <= page.ceil() {
        let rows = buffered.min(page.ceil() as i32);
        return Some((top.min(page.ceil() - f64::from(rows)), rows));
    }
    Some((top, buffered))
}

/// Whether the last layout may be shown on a canvas of another size until the
/// page has laid out again. A busy script can delay that for seconds. Without
/// anything on screen a document of the wrong size is better than none. A new
/// height alone, as when a bar above the page disappears, moves little.
fn shows_previous_layout(empty: bool, layout: (i32, i32), canvas: (i32, i32)) -> bool {
    empty || layout.0 == canvas.0
}

#[cfg(test)]
#[test]
fn a_page_shows_its_first_layout_while_a_new_size_is_pending() {
    // Leaving the home page hides the bookmarks bar.
    assert!(shows_previous_layout(true, (1200, 700), (1200, 735)));
    assert!(shows_previous_layout(false, (1200, 700), (1200, 735)));
    // A new width wraps text elsewhere. Keep the pixels already on screen.
    assert!(shows_previous_layout(true, (1200, 700), (900, 700)));
    assert!(!shows_previous_layout(false, (1200, 700), (900, 700)));
}

#[cfg(test)]
#[test]
fn scroll_paint_region_covers_nearby_viewports_and_respects_the_pixel_limit() {
    assert_eq!(paint_region(800, 400, 0.0, 400.0), Some((0.0, 400)));
    for scroll in [0., 0.5, 1.] {
        assert_eq!(paint_region(800, 400, scroll, 401.), Some((0., 401)));
    }
    assert_eq!(paint_region(800, 400, 0.25, 400.25), Some((0., 401)));
    for scroll in [9550., 9599.5, 9600.] {
        assert_eq!(paint_region(800, 400, scroll, 10000.), Some((9200., 800)));
    }
    for scroll in [0.0, 110.0, 399.5, 500.0, 600.0, 801.5, 60_001.0] {
        let (top, height) = paint_region(800, 400, scroll, 10000.0).unwrap();
        assert!(top <= (scroll - 100.0_f64).max(0.0));
        assert!(top + f64::from(height) >= scroll + 500.0);
    }
    let (_, height) = paint_region(7680, 2160, 600.0, 10000.0).unwrap();
    assert!(height >= 2160);
    assert!(7680 * height as usize <= crate::raster::MAX_TILE_PIXELS);
}

impl Tab {
    fn target_scroll(&self) -> f64 {
        self.restored_scroll
            .or_else(|| self.jump.map(|offset| offset / self.scale()))
            .unwrap_or_else(|| self.scroll())
    }

    fn saved(&self) -> restore::SavedTab {
        let mut saved = restore::SavedTab::new(&self.committed, self.zoom, self.target_scroll());
        saved.organization = self.organization.clone();
        saved
    }

    fn update_tab_label(&self) {
        let Some(ui) = &self.ui else { return };
        let title = if self.address.is_empty() {
            crate::ui!("新しいタブ", "New tab")
        } else {
            &self.title
        };
        let heading = |group: &str| format!("[{group}] {title}");
        let (mut label, mut tooltip) = if let Some(group) = &self.organization.group {
            let mut shortened = group.chars().take(8).collect::<String>();
            if shortened.len() < group.len() {
                shortened.push('…');
            }
            (heading(&shortened), heading(group))
        } else if self.organization.pinned {
            (
                format!("📌 {title}"),
                crate::ui_format!("ピン留め · {title}", "Pinned · {title}"),
            )
        } else {
            (title.to_owned(), title.to_owned())
        };
        if self.queued_open {
            label.insert_str(0, crate::ui!("待機 · ", "Waiting · "));
        }
        if self.discarded {
            label.insert_str(0, crate::ui!("休止 · ", "Suspended · "));
            tooltip.push_str(crate::ui!(" · 休止中", " · Suspended"));
        }
        if !self.address.is_empty() {
            tooltip.push('\n');
            tooltip.push_str(&self.address);
        }
        unsafe {
            gtk_label_set_text(ui.label, ctext(&label).as_ptr());
            atk_object_set_name(
                gtk_widget_get_accessible(ui.selector),
                ctext(&tooltip).as_ptr(),
            );
        }
    }

    fn set_tab_icon(&mut self, icon: Option<Vec<u8>>) {
        let icon = icon.filter(|pixels| pixels.len() == 16 * 16 * 4);
        if self.icon_rgba == icon {
            return;
        }
        if let Some(ui) = &self.ui {
            unsafe {
                let visible = icon
                    .as_ref()
                    .is_some_and(|rgba| set_rgba_image(ui.favicon, rgba, 16, 16));
                if !visible {
                    gtk_image_set_from_pixbuf(ui.favicon, ptr::null_mut());
                }
                gtk_widget_set_visible(ui.favicon, visible.into());
                gtk_widget_set_visible(ui.fallback_icon, (!visible).into());
            }
        }
        self.icon_rgba = icon;
    }

    fn live_thumbnail(&self) -> Option<Thumbnail> {
        if self.pending_destination {
            return None;
        }
        let viewport = Rect {
            width: self.viewport.width * self.scale(),
            height: self.viewport.height * self.scale(),
            ..Rect::default()
        };
        self.tile
            .as_ref()?
            .thumbnail(viewport, self.scroll_pixels())
    }

    fn show_preview(&mut self) {
        let live = self.live_thumbnail();
        let preview = live.as_ref().or(self.discarded_thumbnail.as_ref());
        unsafe {
            let popover = gtk_popover_new(self.tab_ui().selector);
            gtk_popover_set_modal(popover, 0);
            gtk_popover_set_position(popover, 3);
            gtk_widget_set_name(popover, c"hayate-menu".as_ptr());
            let content = gtk_box_new(BOX_VERTICAL, 6);
            if let Some(preview) = preview {
                let image = gtk_image_new();
                if set_rgba_image(image, &preview.rgba, preview.width, preview.height) {
                    gtk_box_pack_start(content, image, 0, 0, 0);
                } else {
                    gtk_widget_destroy(image);
                }
            }
            let title = gtk_label_new(ctext(&self.title).as_ptr());
            let address = gtk_label_new(ctext(&self.displayed_address).as_ptr());
            style_class(title, c"hayate-search-title");
            style_class(address, c"hayate-search-address");
            for label in [title, address] {
                gtk_label_set_xalign(label, 0.0);
                gtk_label_set_max_width_chars(label, 34);
                gtk_label_set_ellipsize(label, 3);
                gtk_box_pack_start(content, label, 0, 0, 0);
            }
            gtk_container_add(popover, content);
            gtk_widget_show_all(content);
            gtk_popover_popup(popover);
            self.preview_popover = popover;
        }
    }

    fn cancel(&mut self) {
        self.stop_autoscroll();
        self.loading = false;
        self.pending_destination = false;
        self.traversing = false;
        self.initial_scroll_delta = 0.0;
        if let Some(cancel) = self.cancel.take() {
            cancel.store(true, Ordering::Relaxed);
            self.commands.cancel();
        }
    }

    fn navigate(&mut self, action: Action) {
        let action = match action {
            Action::Reload | Action::ReloadUncached
                if self
                    .local_grant
                    .as_ref()
                    .is_some_and(|url| url.as_str() == self.displayed_address) =>
            {
                local_file::open(self.local_grant.clone(), true)
            }
            Action::Local(Ok((ref url, _)), _) => {
                self.local_grant = Some(url.clone());
                action
            }
            _ => action,
        };
        self.pending_restore = false;
        let scroll = self.scroll();
        self.cancel();
        self.traversing = matches!(action, Action::Back | Action::Forward);
        let (version, cancel) = self.begin();
        if self
            .commands
            .send(Command::Navigate {
                action,
                version,
                scroll,
                cancel,
            })
            .is_err()
        {
            self.cancel();
            self.status = crate::ui!("タブの処理が終了しました。", "Tab process ended.").to_owned();
        }
    }

    fn begin(&mut self) -> (u64, Arc<AtomicBool>) {
        // Clicks and form actions queue behind the current task. Only a new
        // navigation, Stop or closing the tab cancels outstanding work.
        self.stop_autoscroll();
        self.version += 1;
        self.jump = None;
        self.jump_left = None;
        self.press = None;
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = Some(Arc::clone(&cancel));
        (self.version, cancel)
    }

    fn scroll_pixels(&self) -> f64 {
        unsafe { gtk_adjustment_get_value(self.adjustment) }
    }

    fn scroll(&self) -> f64 {
        self.scroll_pixels() / self.scale()
    }

    fn left_pixels(&self) -> f64 {
        unsafe { gtk_adjustment_get_value(self.horizontal_adjustment) }
    }

    fn document_point(&self, x: f64, y: f64) -> (f64, f64) {
        let scale = self.scale();
        (
            (x + self.left_pixels()) / scale,
            (y + self.scroll_pixels()) / scale,
        )
    }

    fn scale(&self) -> f64 {
        crate::desktop::dpi::page(self.zoom)
    }

    fn widget_rect(&self) -> Rect {
        unsafe {
            Rect {
                width: f64::from(gtk_widget_get_allocated_width(self.canvas)),
                height: f64::from(gtk_widget_get_allocated_height(self.canvas)),
                ..Rect::default()
            }
        }
    }

    fn apply_jump(&mut self) {
        let viewport = self.widget_rect();
        if viewport.width <= 1.0 || viewport.height <= 1.0 {
            return;
        }
        let mut changed = false;
        for (axis, (bar, adjustment, page_size, extent, jump)) in [
            (
                self.horizontal_bar,
                self.horizontal_adjustment,
                viewport.width,
                self.page_width,
                self.jump_left.take(),
            ),
            (
                self.scrollbar,
                self.adjustment,
                viewport.height,
                self.page_height.unwrap_or_default(),
                self.jump.take(),
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let upper = page_size.max(extent * self.scale());
            let visible = self.user_scroll[axis] && upper > page_size + 0.5;
            unsafe {
                if (gtk_widget_get_visible(bar) != 0) != visible {
                    gtk_widget_set_visible(bar, visible.into());
                }
                if gtk_adjustment_get_upper(adjustment) != upper
                    || gtk_adjustment_get_page_size(adjustment) != page_size
                {
                    gtk_adjustment_configure(
                        adjustment,
                        jump.unwrap_or_else(|| gtk_adjustment_get_value(adjustment)),
                        0.0,
                        upper,
                        48.0,
                        page_size * 0.9,
                        page_size,
                    );
                    changed = true;
                } else if let Some(offset) = jump {
                    gtk_adjustment_set_value(adjustment, offset);
                    changed = true;
                }
            }
        }
        if changed {
            self.scroll_changed();
            self.report_viewport_offset();
        }
    }

    fn scroll_by(&self, delta: [f64; 2]) -> bool {
        let mut handled = false;
        for (i, adjustment) in [self.horizontal_adjustment, self.adjustment]
            .into_iter()
            .enumerate()
        {
            if self.user_scroll[i] && delta[i].is_finite() && delta[i] != 0. {
                unsafe {
                    gtk_adjustment_set_value(
                        adjustment,
                        gtk_adjustment_get_value(adjustment) + delta[i],
                    );
                }
                handled = true;
            }
        }
        if handled {
            self.scroll_changed();
            self.report_viewport_offset();
        }
        handled
    }

    fn scroll_to(&self, offset: f64) {
        unsafe { gtk_adjustment_set_value(self.adjustment, offset) };
        self.scroll_changed();
        self.report_viewport_offset();
    }

    fn scroll_changed(&self) {
        self.position_editor();
        unsafe { gtk_widget_queue_draw(self.canvas) };
    }

    fn report_viewport_offset(&self) {
        // window.scrollX/Y and scroll events also depend on this on pages
        // without intersection observers or sticky elements.
        let current = (
            self.version,
            [self.left_pixels() / self.scale(), self.scroll()],
        );
        if self.reported_viewport_offset.get() != Some(current)
            && self
                .commands
                .send(Command::ViewportOffset {
                    document: self.permission_document,
                    version: current.0,
                    position: current.1,
                })
                .is_ok()
        {
            self.reported_viewport_offset.set(Some(current));
        }
    }

    fn scroll_at(&self, (x, y): (f64, f64), delta: [f64; 2]) -> bool {
        let scale = self.scale();
        let (x, y) = self.document_point(x, y);
        if self.scroll_regions.iter().any(|(bounds, axes)| {
            (0..2).any(|axis| axes[axis] && delta[axis] != 0.0)
                && (bounds.x..bounds.right()).contains(&x)
                && (bounds.y..bounds.bottom()).contains(&y)
        }) && self
            .commands
            .send(Command::Scroll {
                document: self.permission_document,
                x,
                y,
                delta: delta.map(|axis| axis / scale),
                version: self.version,
            })
            .is_ok()
        {
            return true;
        }
        self.scroll_by(delta)
    }

    fn stop_autoscroll(&mut self) -> bool {
        if self.autoscroll.take().is_none() {
            return false;
        }
        self.update_pointer();
        true
    }

    fn update_pointer(&self) {
        let name = if self.autoscroll.as_ref().is_some_and(|scroll| scroll.active) {
            Some("all-scroll")
        } else {
            self.cursor.as_deref()
        };
        unsafe {
            let window = gtk_widget_get_window(self.canvas);
            if !window.is_null() {
                let cursor = name.map_or(ptr::null_mut(), |name| {
                    gdk_cursor_new_from_name(
                        gtk_widget_get_display(self.canvas),
                        ctext(name).as_ptr(),
                    )
                });
                gdk_window_set_cursor(window, cursor);
                if !cursor.is_null() {
                    g_object_unref(cursor.cast());
                }
            }
        }
    }

    fn position_editor(&self) {
        let Some(editor) = &self.editor else {
            return;
        };
        if !matches!(editor.kind, NativeControl::Dropdown(_)) {
            self.input.position(
                editor.rect,
                self.scale(),
                [self.left_pixels(), self.scroll_pixels()],
            );
            return;
        }
        let scale = self.scale();
        let left = editor.rect.x * scale - self.left_pixels();
        let top = editor.rect.y * scale - self.scroll_pixels();
        let bottom = top + (editor.rect.height * scale);
        let visible = top >= 0.0
            && bottom <= self.widget_rect().height
            && left < self.widget_rect().width
            && left + editor.rect.width * scale > 0.;
        unsafe {
            gtk_widget_set_margin_start(editor.widget, left.round().max(0.0) as c_int);
            gtk_widget_set_margin_top(editor.widget, top.round().max(0.0) as c_int);
            gtk_widget_set_size_request(
                editor.widget,
                (editor.rect.width * scale).round() as c_int,
                (editor.rect.height * scale).round() as c_int,
            );
            gtk_widget_set_visible(editor.widget, visible.into());
        }
    }

    fn resize(&mut self, zoom: u16) {
        let scale = crate::desktop::dpi::page(zoom);
        let mut viewport = unsafe {
            Viewport {
                width: f64::from(gtk_widget_get_allocated_width(self.canvas)) / scale,
                height: f64::from(gtk_widget_get_allocated_height(self.canvas)) / scale,
            }
        };
        if viewport.width <= 1.0 || viewport.height <= 1.0 {
            if zoom == self.zoom {
                return;
            }
            let ratio = f64::from(self.zoom) / f64::from(zoom);
            viewport = Viewport {
                width: self.viewport.width * ratio,
                height: self.viewport.height * ratio,
            };
        }
        if zoom != self.zoom
            || viewport.width != self.viewport.width
            || viewport.height != self.viewport.height
        {
            let _ = self.commands.send(Command::Resize {
                viewport,
                zoom,
                scroll: self.target_scroll(),
            });
            // Keep the last displayed tile while the worker lays out the new size.
            self.paint_key = None;
            // The first pixels of a document are still worth showing.
            if self.tile.is_some() || zoom != self.zoom {
                self.first_paint_sequence = self.paint_sequence + 1;
            }
            if self.zoom != zoom {
                self.jump_left = Some(
                    self.jump_left.unwrap_or_else(|| self.left_pixels()) / self.scale() * scale,
                );
                self.jump = Some(self.target_scroll() * scale);
                self.zoom = zoom;
                self.apply_jump();
                self.scroll_changed();
            }
            self.viewport = viewport;
        }
    }

    fn accept(&mut self, view: View, callbacks: *mut c_void, search: Option<&str>) {
        if view.version != self.version {
            return;
        }
        self.translated = view.translated;
        self.settings_changed = view.settings_changed;
        self.settings_dialog_open = view.settings_dialog_open;
        if let Some(request) = view.extension_permission {
            extension_ui::request_permission(self, request);
        }
        if let Some(request) = view.file_picker {
            file_ui::open(self, request);
        }
        if view.committed {
            self.discarded_thumbnail = None;
            if view.visit {
                self.committed.clone_from(&view.url);
            } else {
                self.committed.clear();
            }
        }
        self.home = view.home;
        self.show_home_sites = view.home && view.show_home_sites;
        self.connection_security = view.connection_security;
        if self.permission_document != view.document_id {
            self.press = None;
            self.reported_viewport_offset.set(None);
        }
        self.permission_document = view.document_id;
        if let Some(text) = view.clipboard {
            context_menu::copy_text(self.canvas, &text);
        }
        if let Some(image) = view.clipboard_image {
            context_menu::copy_image(self.canvas, &image);
        }
        if let Some(selection) = view.selection {
            self.selection = selection;
            unsafe { gtk_widget_queue_draw(self.canvas) };
        }
        if let Some(target) = view.drag_target
            && let Some(press) = &mut self.press
            && press.document_point == target.point
        {
            press.uri = target.uri;
        }
        if view.committed || !view.loading && !self.discarded || view.tab_icon.is_some() {
            self.set_tab_icon(view.tab_icon);
        }
        self.title = view.title;
        if view.committed || view.done {
            self.traversing = false;
            self.displayed_address.clone_from(&view.url);
        }
        self.pending_destination =
            view.loading && self.page_height.is_some() && view.url != self.displayed_address;
        self.address = view.url;
        self.status = view.status;
        self.back = view.back;
        self.forward = view.forward;
        if let Some(regions) = view.scroll_regions {
            self.scroll_regions = regions;
        }
        if let Some(scroll) = &mut self.autoscroll {
            if view.autoscroll {
                scroll.active = true;
                self.update_pointer();
            } else if view.done && !scroll.active {
                self.stop_autoscroll();
            }
        }
        self.loading = view.loading && self.cancel.is_some();
        if view.done {
            self.cancel = None;
        }
        if let Some(height) = view
            .page_height
            .filter(|height| height.is_finite() && *height > 0.0)
        {
            if view.committed {
                if view.visit
                    && view.done
                    && !view.loading
                    && let Ok(title) = std::env::var("HAYATE_TAB_TRACE_TITLE")
                    && self.title.contains(&title)
                {
                    eprintln!(
                        "tab-trace {} layout {} {}",
                        self.id,
                        self.engine.as_ref().map_or(0, engine::Client::pid),
                        self.address,
                    );
                }
                self.tile = None;
            }
            // Invalidate in-flight pixels on navigation or geometry changes.
            // For animation within a document, present the completed frame
            // while paint_key below schedules the newest layout. Discarding
            // both would starve rendering when layout runs faster than paint.
            if self.rendered_zoom != view.zoom
                || view.committed
                || self.rendered_document != (view.version, view.document_id)
                || self.rendered_viewport.is_none_or(|old| {
                    engine::canvas_size(old, self.rendered_zoom)
                        != engine::canvas_size(view.viewport, view.zoom)
                })
            {
                self.first_paint_sequence = self.paint_sequence + 1;
            }
            if let Some(background) = view.page_background {
                self.page_background = background;
            }
            self.rendered_zoom = view.zoom;
            self.rendered_viewport = Some(view.viewport);
            self.rendered_document = (view.version, view.document_id);
            self.layout_generation = view.layout_generation;
            self.restored_scroll = None;
            self.page_height = Some(height);
            self.page_width = view.page_width.max(0.);
            self.user_scroll = view.user_scroll;
            self.paint_key = None;
            if self.tile.is_none() {
                unsafe { gtk_widget_queue_draw(self.canvas) };
            }
        }
        if let Some(offset) = view.jump_left.filter(|offset| offset.is_finite()) {
            self.jump_left = Some(offset * self.scale());
        }
        if let Some(offset) = view.jump {
            self.jump = Some(offset * self.scale());
        }
        if view.committed || view.done {
            let delta = std::mem::take(&mut self.initial_scroll_delta);
            if view.committed && delta != 0.0 {
                self.jump = Some((self.jump.unwrap_or_default() + delta).max(0.0));
            }
        }
        if view.scroll_delta != [0.; 2] {
            self.scroll_by(view.scroll_delta.map(|delta| delta * self.scale()));
        }
        self.update_tab_label();
        if let Some(update) = view.find {
            self.find = update.result;
            if update.reveal
                && search == Some(self.find.query.as_str())
                && let Some(rect) = self.find.target()
            {
                let height = self.widget_rect().height;
                let top = self.scroll_pixels();
                let scale = self.scale();
                let left = self.left_pixels();
                let width = self.widget_rect().width;
                if rect.x * scale < left || rect.right() * scale > left + width {
                    self.jump_left = Some((rect.x * scale - width / 3.).max(0.));
                }
                if rect.y * scale < top || rect.bottom() * scale > top + height {
                    self.jump = Some((rect.y * scale - height / 3.0).max(0.0));
                }
            }
            unsafe { gtk_widget_queue_draw(self.canvas) };
        }
        self.show_editor(view.editor, callbacks);
        self.input.flush(self);
        if let Some((rect, message)) = view.validation_message {
            select_ui::show_validation(self, rect, &message);
        }
        self.hovered_link = view.hovered_link;
        if self.cursor != view.cursor {
            self.cursor = view.cursor;
            self.update_pointer();
        }
    }

    fn layout_fits(&self) -> bool {
        let widget = self.widget_rect();
        self.rendered_zoom == self.zoom
            && self.rendered_viewport.is_some_and(|viewport| {
                engine::canvas_size(viewport, self.rendered_zoom)
                    == (widget.width as i32, widget.height as i32)
            })
    }

    fn layout_previews(&self) -> bool {
        self.rendered_zoom != self.zoom
            || self.rendered_viewport.is_some_and(|viewport| {
                shows_previous_layout(
                    self.tile.is_none(),
                    engine::canvas_size(viewport, self.rendered_zoom),
                    engine::canvas_size(self.viewport, self.zoom),
                )
            })
    }

    fn tile_matches_scroll(&self) -> bool {
        self.tile_left == self.left_pixels()
            && self
                .tile
                .as_ref()
                .is_some_and(|tile| tile.overlap(self.widget_rect(), self.scroll_pixels()) > 0.0)
    }

    fn trace_paint(&self, event: &str, sequence: u64) {
        if engine::tracing()
            && let Some(client) = &self.engine
        {
            engine::trace(event, client.pid(), sequence, 0);
        }
    }

    fn request_paint(&mut self, live_resize: bool) {
        // Rasterize the last committed layout at the requested zoom even
        // while the page thread is busy. Its layout key stays unchanged.
        let dpi = unsafe { gtk_widget_get_scale_factor(self.canvas) };
        if dpi != self.paint_dpi {
            self.paint_dpi = dpi;
            self.first_paint_sequence = self.paint_sequence + 1;
            self.paint_key = None;
        }
        // Keep only the latest desired viewport while one packet is in flight.
        if self.paint_pending {
            return;
        }
        let use_preview = live_resize || self.layout_previews();
        if self.page_height.is_none() || !self.engine_online || !use_preview && !self.layout_fits()
        {
            return;
        }
        let Some(viewport) = self.rendered_viewport else {
            return;
        };
        let size = engine::canvas_size(viewport, self.rendered_zoom);
        let (width, height) = engine::canvas_size(self.viewport, self.zoom);
        let scroll = self.scroll_pixels();
        let page = self.page_height.unwrap_or_default() * self.scale();
        let Some((top, full_height)) = paint_region(width, height, scroll, page) else {
            return;
        };
        // Prioritize the requested viewport after a jump past the buffered tile.
        // The next regular request fills in the surrounding scroll area.
        let (top, height) = if self.tile.is_some() && !self.tile_matches_scroll() {
            (scroll, height)
        } else {
            (top, full_height)
        };
        let key = (width, height, self.zoom, top.to_bits());
        let left = self.left_pixels();
        if self.paint_key == Some(key) && self.paint_left == left {
            return;
        }
        self.paint_left = left;
        self.paint_key = Some(key);
        self.paint_pending = true;
        self.paint_sequence += 1;
        self.trace_paint("request", self.paint_sequence);
        if self
            .commands
            .paint(engine::PaintRequest {
                sequence: self.paint_sequence,
                dpi,
                base: if self.tile.is_some()
                    && self.displayed_paint_sequence >= self.first_paint_sequence
                {
                    self.displayed_paint_sequence
                } else {
                    0
                },
                width,
                height,
                zoom: self.zoom,
                left,
                top,
                expected_layout: Some((
                    self.rendered_document.0,
                    self.rendered_document.1,
                    size,
                    self.rendered_zoom,
                    self.layout_generation,
                )),
            })
            .is_err()
        {
            self.engine_stopped();
        }
    }

    fn accept_tile(
        &mut self,
        sequence: u64,
        tile: Tile,
        damage: Option<engine::Damage>,
        live_resize: bool,
    ) {
        if sequence < self.first_paint_sequence
            || sequence <= self.displayed_paint_sequence
            || sequence != self.paint_sequence
        {
            return;
        }
        if !(self.layout_fits() || live_resize || self.layout_previews())
            || self.paint_dpi != unsafe { gtk_widget_get_scale_factor(self.canvas) }
        {
            self.paint_key = None;
            return;
        }
        let viewport = self.widget_rect();
        let scroll = self.scroll_pixels();
        if self.tile.as_ref().is_some_and(|old| {
            self.tile_zoom == self.zoom
                && self.tile_left == self.left_pixels()
                && old.overlap(viewport, scroll) > tile.overlap(viewport, scroll)
        }) {
            self.paint_key = None;
            return;
        }
        let offset = tile.top - scroll;
        let unchanged = tile.pixels.is_empty();
        if let Some(rect) = damage {
            if self.tile.as_mut().is_none_or(|old| {
                rect.apply(self.displayed_paint_sequence, old, &tile)
                    .is_err()
            }) {
                self.first_paint_sequence = self.paint_sequence + 1;
                self.paint_key = None;
                return;
            }
        } else {
            if self.tile.is_none()
                && let Some(engine) = &self.engine
            {
                engine.console.push("[UI] first paint");
            }
            self.tile_zoom = self.zoom;
            self.tile = Some(tile);
        }
        self.tile_left = self.paint_left;
        self.displayed_paint_sequence = sequence;
        if !unchanged {
            if let Some(rect) = damage.filter(|_| {
                self.tile_zoom == self.zoom
                    && self.layout_fits()
                    && self.tile_matches_scroll()
                    && !live_resize
            }) {
                if let Some([x, y, w, h]) = rect.redraw_area(offset, viewport.height as i32) {
                    unsafe { gtk_widget_queue_draw_area(self.canvas, x, y, w, h) };
                    return;
                }
            } else {
                unsafe { gtk_widget_queue_draw(self.canvas) };
                return;
            }
        }
        self.trace_paint("unchanged", sequence);
    }

    fn release_paint(&mut self) {
        if self.tile.is_some() || self.paint_pending || self.paint_key.is_some() {
            if self.tile.is_some() {
                self.discarded_thumbnail = self.live_thumbnail();
            }
            self.tile = None;
            self.paint_pending = false;
            self.paint_key = None;
            self.first_paint_sequence = self.paint_sequence + 1;
            self.commands.release_paint();
        }
    }

    fn engine_stopped(&mut self) {
        if self.engine_online {
            self.engine_online = false;
            self.slow_script = 0;
            self.stop_autoscroll();
            self.pending_destination = false;
            self.cancel.take();
            self.status =
                crate::ui!("ページ処理プロセスが終了しました。", "Page process ended.").to_owned();
        }
    }

    fn show_editor(&mut self, editor: Option<Editor>, callbacks: *mut c_void) {
        let create = self.editor.as_ref().map(|e| e.id) != editor.as_ref().map(|e| e.id);
        let mut closed_dropdown = false;
        if create {
            if let Some(previous) = self.editor.take()
                && matches!(previous.kind, NativeControl::Dropdown(_))
            {
                closed_dropdown = true;
                unsafe { gtk_widget_destroy(previous.widget) }
            }
            self.input.reset();
        }
        let Some(editor) = editor else { return };
        if !matches!(editor.kind, EditorKind::Dropdown { .. }) {
            if let EditorKind::Entry { ref value, .. } = editor.kind
                && let Some(field) = editor.credential_field
                && self.input.edited.replace(false)
            {
                if self.passwords_enabled {
                    password_ui::remember(self, field, value);
                }
            }
            let kind = if matches!(editor.kind, EditorKind::Textarea(_)) {
                NativeControl::Textarea
            } else {
                NativeControl::Entry
            };
            self.editor = Some(NativeEditor {
                id: editor.id,
                widget: self.canvas,
                source: self.canvas,
                kind,
                rect: editor.rect,
                credential_field: editor.credential_field,
                credential_has_login: editor.credential_has_login,
            });
            if create {
                // A click has already focused the page. A script must not take
                // the keyboard away from the address bar or a panel.
                if closed_dropdown {
                    unsafe { gtk_widget_grab_focus(self.canvas) };
                }
                self.input.focus(self.canvas);
            }
            self.position_editor();
            return;
        }
        unsafe {
            if create {
                let (widget, source, kind) = match editor.kind {
                    EditorKind::Entry { .. } | EditorKind::Textarea(_) => unreachable!(),
                    EditorKind::Dropdown {
                        options,
                        active,
                        multiple,
                    } => {
                        let widget = gtk_box_new(BOX_VERTICAL, 0);
                        let picker =
                            select_ui::Picker::new(widget, options, active, multiple, callbacks);
                        (widget, picker.list, NativeControl::Dropdown(picker))
                    }
                };
                style_class(widget, c"hayate-page-control");
                gtk_widget_set_halign(widget, ALIGN_START);
                gtk_widget_set_valign(widget, ALIGN_START);
                gtk_overlay_add_overlay(self.overlay, widget);
                self.editor = Some(NativeEditor {
                    id: editor.id,
                    widget,
                    source,
                    kind,
                    rect: editor.rect,
                    credential_field: editor.credential_field,
                    credential_has_login: editor.credential_has_login,
                });
            }
            let native = self.editor.as_mut().unwrap();
            native.rect = editor.rect;
            native.credential_field = editor.credential_field;
            native.credential_has_login = editor.credential_has_login;
            let widget = native.widget;
            if create {
                gtk_widget_show_all(widget);
            }
            self.position_editor();
            if create {
                gtk_widget_grab_focus(widget);
                if let NativeControl::Dropdown(picker) = &self.editor.as_ref().unwrap().kind {
                    picker.open(widget, editor.rect.width * self.scale());
                }
            }
        }
    }
}

impl Drop for Tab {
    fn drop(&mut self) {
        self.cancel();
    }
}

struct State {
    modules: crate::browser::settings::Modules,
    single_page_links: crate::browser::settings::SinglePageLinks,
    layout: *mut Widget,
    toolbar: *mut Widget,
    address_slot: *mut Widget,
    omnibox: *mut Widget,
    page_host: *mut Widget,
    settings_button: *mut Widget,
    home_button: *mut Widget,
    split: Option<workspace::Split>,
    profile: Option<std::path::PathBuf>,
    package_smoke_report: Option<std::path::PathBuf>,
    updates: updates::Updates,
    cookies: Arc<crate::browser::cookies::CookieJar>,
    private_storage: Arc<crate::browser::storage::Store>,
    data_dialog: Option<data_ui::Dialog>,
    spare_engine: Option<(engine::Client, Instant)>,
    next_spare: Option<Instant>,
    prewarm_tabs: bool,
    tab_limit: usize,
    discard_after_minutes: u16,
    window: *mut Widget,
    page_overlay: *mut Widget,
    content: *mut Widget,
    connection_button: *mut Widget,
    shown_connection: (ConnectionSecurity, bool),
    site_popover: *mut Widget,
    site_title: *mut Widget,
    site_detail: *mut Widget,
    site_cert: *mut Widget,
    site_data_button: *mut Widget,
    site_data_target: Option<url::Url>,
    site_permissions: site_ui::Widgets,
    notebook: *mut Widget,
    tab_bar: tab_bar::Widgets,
    horizontal_tab_width: u16,
    vertical_tab_width: u16,
    address: *mut Widget,
    status: *mut Widget,
    back: *mut Widget,
    forward: *mut Widget,
    reload: *mut Widget,
    extension_profile: Option<std::path::PathBuf>,
    extension_widgets: extension_ui::Widgets,
    shown_zoom: u16,
    tabs: Vec<Tab>,
    next_tab: u64,
    shown_tab: Option<u64>,
    loading: bool,
    shown_address: Option<(u64, String, bool, bool)>,
    show_full_url: bool,
    callbacks: *mut c_void,
    alive: bool,
    fullscreen: bool,
    media_fullscreen: bool,
    library: library::Library,
    library_widgets: library_ui::LibraryWidgets,
    menu_widgets: menu_ui::Widgets,
    password_button: *mut Widget,
    password_save_ready: bool,
    tools: *mut Widget,
    agent: agent_ui::Panel,
    tab_search: Option<tab_search::Widgets>,
    tab_hover: Option<(u64, Instant)>,
    context_popup: Option<context_menu::Popup>,
    tab_popup: Option<tab_menu::Popup>,
    workspace_popup: Option<workspace::Popup>,
    style_provider: *mut Widget,
    theme: Theme,
    ui_font: crate::fonts::ui::UiFont,
    appearance_style: crate::browser::settings::AppearanceStyle,
    default_zoom: u16,
    bookmarks_bar: BookmarksBar,
    bookmarks_dirty: bool,
    settings_path: Option<std::path::PathBuf>,
    english_ui: bool,
    settings_stamp: Option<std::time::SystemTime>,
    next_settings_check: Instant,
    next_drag_layout: Instant,
    frame_period: u64,
    last_frame_poll: Option<Instant>,
    find_widgets: Option<find_ui::Widgets>,
    find_open: bool,
    find_query: String,
    downloads: download_ui::Downloads,
    restore: Option<restore::Store>,
    next_save: Instant,
}

// A tab's native widgets keep this target when they move between windows.
struct CallbackTarget(RefCell<Weak<RefCell<State>>>);

impl CallbackTarget {
    fn pointer(&self) -> *mut c_void {
        std::ptr::from_ref(self).cast_mut().cast()
    }

    fn state(data: *mut c_void) -> Option<Rc<RefCell<State>>> {
        // Window and tab owners keep their signal data alive until their widgets are gone.
        unsafe { data.cast::<Self>().as_ref() }?
            .0
            .borrow()
            .upgrade()
    }
}

struct OpenWindow {
    state: Rc<RefCell<State>>,
    _callbacks: Box<CallbackTarget>,
    timer: c_uint,
    playout_timer: Option<c_uint>,
}

impl Drop for OpenWindow {
    fn drop(&mut self) {
        for id in std::iter::once(self.timer).chain(self.playout_timer) {
            unsafe {
                if !g_main_context_find_source_by_id(ptr::null_mut(), id).is_null() {
                    g_source_remove(id);
                }
            }
        }
    }
}

thread_local! {
    static WINDOWS: RefCell<Vec<OpenWindow>> = const { RefCell::new(Vec::new()) };
}

impl Drop for State {
    fn drop(&mut self) {
        if let Err(error) = self.cookies.flush() {
            crate::ui_eprintln!(
                "Cookie を保存できません: {error}",
                "Could not save cookies: {error}"
            );
        }
    }
}

impl State {
    fn current(&self) -> Option<usize> {
        if let Some(split) = self.split {
            return self.tabs.iter().position(|tab| tab.id == split.focused);
        }
        if self.notebook.is_null() {
            return (!self.tabs.is_empty()).then_some(0);
        }
        let page = unsafe { gtk_notebook_get_current_page(self.notebook) };
        usize::try_from(page)
            .ok()
            .filter(|&index| index < self.tabs.len())
    }

    fn create(&mut self, address: String) {
        let zoom = self.default_zoom;
        self.create_tab(address, zoom, None);
    }

    fn spawn_window(private: bool) -> std::io::Result<()> {
        let mut command = std::process::Command::new(std::env::current_exe()?);
        if private {
            command.arg("--private");
        }
        command.arg("--browse").env_remove("KAZE_PRIVATE");
        command.spawn()?;
        Ok(())
    }

    fn new_window(&mut self, private: bool) {
        if (private && !self.modules.private_window) || (!private && !self.modules.windows) {
            return;
        }
        if let Err(error) = Self::spawn_window(private) {
            unsafe {
                gtk_label_set_text(self.status, ctext(&error.to_string()).as_ptr());
            }
        }
    }

    fn move_tab(&mut self, right: bool) {
        if self.notebook.is_null() {
            return;
        }
        let Some(index) = self.current() else { return };
        let target = if right {
            (index + 1..self.tabs.len()).find(|&other| self.same_workspace(index, other))
        } else {
            (0..index)
                .rev()
                .find(|&other| self.same_workspace(index, other))
        };
        let Some(target) = target else { return };
        let current = &self.tabs[index].organization;
        let adjacent = &self.tabs[target].organization;
        if current.pinned != adjacent.pinned {
            return;
        }
        if current == adjacent {
            self.reorder_tab(index, target);
        } else {
            let group = self.tab_block(index);
            let next = self.tab_block(target);
            let (left, right) = if right { (group, next) } else { (next, group) };
            let affected = left.start..right.end;
            self.tabs[affected.clone()].rotate_left(left.len());
            for position in affected {
                let tab = &self.tabs[position];
                unsafe {
                    gtk_notebook_reorder_child(self.notebook, tab.tab_ui().slot, position as c_int);
                    gtk_box_reorder_child(
                        self.tab_bar.strip(),
                        tab.tab_ui().header,
                        position as c_int,
                    );
                }
            }
            self.update_chrome();
        }
        self.save_session();
    }

    fn tab_block(&self, index: usize) -> std::ops::Range<usize> {
        let Some(group) = &self.tabs[index].organization.group else {
            return index..index + 1;
        };
        let in_group = |tab: &&Tab| tab.organization.group.as_ref() == Some(group);
        let left = self.tabs[..index].iter().rev().take_while(in_group).count();
        let right = self.tabs[index + 1..].iter().take_while(in_group).count();
        index - left..index + 1 + right
    }

    fn reorder_tab(&mut self, index: usize, target: usize) {
        if index == target {
            return;
        }
        let tab = self.tabs.remove(index);
        unsafe {
            gtk_notebook_reorder_child(self.notebook, tab.tab_ui().slot, target as c_int);
            gtk_box_reorder_child(self.tab_bar.strip(), tab.tab_ui().header, target as c_int);
        }
        self.tabs.insert(target, tab);
        self.update_chrome();
    }

    fn drop_reordered_tab(&mut self, index: usize, target: usize, after: bool) -> bool {
        let current = &self.tabs[index].organization;
        let adjacent = &self.tabs[target].organization;
        if current.pinned != adjacent.pinned {
            return false;
        }
        let (source, boundary) = if current == adjacent {
            (index..index + 1, target + usize::from(after))
        } else {
            let source = self.tab_block(index);
            let destination = self.tab_block(target);
            (
                source,
                if after {
                    destination.end
                } else {
                    destination.start
                },
            )
        };
        let affected = if boundary < source.start {
            let affected = boundary..source.end;
            self.tabs[affected.clone()].rotate_right(source.len());
            affected
        } else if boundary > source.end {
            let affected = source.start..boundary;
            self.tabs[affected.clone()].rotate_left(source.len());
            affected
        } else {
            return true;
        };
        for position in affected {
            let tab = &self.tabs[position];
            unsafe {
                gtk_notebook_reorder_child(self.notebook, tab.tab_ui().slot, position as c_int);
                gtk_box_reorder_child(self.tab_bar.strip(), tab.tab_ui().header, position as c_int);
            }
        }
        self.update_chrome();
        self.save_session();
        true
    }

    fn organize_tab(&mut self, index: usize, organization: restore::Organization) {
        if self.tabs[index].organization == organization {
            return;
        }
        let other_tabs = || {
            self.tabs
                .iter()
                .enumerate()
                .filter(|(position, _)| *position != index)
                .map(|(_, tab)| &tab.organization)
        };
        let target = if organization.pinned {
            other_tabs().take_while(|item| item.pinned).count()
        } else if organization.group.is_some() {
            other_tabs()
                .enumerate()
                .filter_map(|(position, item)| (item == &organization).then_some(position + 1))
                .last()
                .unwrap_or(self.tabs.len() - 1)
        } else {
            self.tabs.len() - 1
        };
        self.end_split();
        self.shown_tab = None;
        self.tabs[index].organization = organization;
        self.tabs[index].update_tab_label();
        self.reorder_tab(index, target);
        self.update_chrome();
        if let Some(search) = &mut self.tab_search
            && search.visible()
        {
            search.refresh(&self.tabs);
        }
        self.save_session();
    }

    fn focus_search(&mut self) {
        self.focus_address();
        unsafe {
            gtk_entry_set_text(self.address, c"? ".as_ptr());
            gtk_editable_set_position(self.address, -1);
        }
    }

    fn open_settings(&mut self) {
        if !self.modules.tabs {
            self.navigate(Action::Address("hayate:settings".into(), None));
            return;
        }
        if let Some(index) = self
            .tabs
            .iter()
            .position(|tab| tab.committed.starts_with("hayate:settings"))
        {
            self.select_tab(index);
        } else {
            self.create("hayate:settings".to_string());
        }
    }

    fn create_tab(&mut self, address: String, zoom: u16, restored_scroll: Option<f64>) {
        let restored = restored_scroll.map(|scroll| (address.clone(), scroll));
        let scroll = restored_scroll.filter(|_| !address.is_empty());
        self.add_tab(Action::Address(address, scroll), zoom, restored, true);
    }

    fn add_tab(
        &mut self,
        action: Action,
        zoom: u16,
        restored: Option<(String, f64)>,
        foreground: bool,
    ) {
        if !self.modules.tabs && !self.tabs.is_empty() {
            if foreground && !matches!(&action, Action::Address(text, _) if text.is_empty()) {
                self.navigate(action);
            }
            return;
        }
        if self.tabs.len() >= self.tab_limit {
            unsafe {
                gtk_label_set_text(
                    self.status,
                    crate::ui!(c"タブ数が上限に達しました。", c"Tab limit reached.").as_ptr(),
                )
            };
            return;
        }
        if foreground {
            self.end_split();
        }
        let organization = if self.modules.workspaces && self.modules.tabs {
            self.current()
                .map(|i| restore::Organization {
                    pinned: false,
                    group: self.tabs[i].organization.group.clone(),
                })
                .unwrap_or_default()
        } else {
            restore::Organization::default()
        };
        self.shown_tab = None;
        let focus_address =
            foreground && matches!(&action, Action::Address(text, _) if text.is_empty());
        let pending_restore = !foreground && restored.is_some();
        let (committed, restored_scroll) = restored.map_or_else(
            || (String::new(), None),
            |(address, scroll)| (address, Some(scroll)),
        );
        let site = library::site_origin(&committed);
        let zoom = site
            .as_deref()
            .and_then(|site| {
                self.library.site_zoom(site).unwrap_or_else(|error| {
                    crate::ui_eprintln!(
                        "サイトの倍率を読み込めません: {error}",
                        "Could not load site zoom: {error}"
                    );
                    None
                })
            })
            .unwrap_or(zoom);
        let (engine, commands, views) = if pending_restore {
            (
                None,
                engine::Tab::dormant(Arc::clone(&self.cookies)),
                mpsc::channel().1,
            )
        } else {
            match self.start_tab_engine(zoom) {
                Ok((engine, commands, views)) => (Some(engine), commands, views),
                Err(error) => {
                    unsafe {
                        gtk_label_set_text(self.status, ctext(&error.to_string()).as_ptr());
                    }
                    return;
                }
            }
        };
        let owner = CallbackTarget::state(self.callbacks).expect("window is alive");
        let callback_target = Box::new(CallbackTarget(RefCell::new(Rc::downgrade(&owner))));
        let callbacks = callback_target.pointer();
        unsafe {
            let surface = gtk_box_new(BOX_HORIZONTAL, 0);
            let scrollbar = gtk_scrollbar_new(BOX_VERTICAL, ptr::null_mut());
            let adjustment = gtk_range_get_adjustment(scrollbar);
            let horizontal_bar = gtk_scrollbar_new(BOX_HORIZONTAL, ptr::null_mut());
            let horizontal_adjustment = gtk_range_get_adjustment(horizontal_bar);
            let canvas = gtk_drawing_area_new();
            drag_ui::connect_page(canvas, callbacks);
            let overlay = gtk_overlay_new();
            gtk_widget_set_can_focus(canvas, 1);
            gtk_widget_add_events(
                canvas,
                BUTTON_PRESS_MASK
                    | BUTTON_RELEASE_MASK
                    | POINTER_MOTION_MASK
                    | LEAVE_NOTIFY_MASK
                    | SCROLL_MASK
                    | SMOOTH_SCROLL_MASK,
            );
            gtk_widget_add_events(surface, SCROLL_MASK | SMOOTH_SCROLL_MASK);
            gtk_container_add(overlay, canvas);
            gtk_widget_set_halign(scrollbar, ALIGN_END);
            gtk_widget_set_valign(horizontal_bar, ALIGN_END);
            for bar in [horizontal_bar, scrollbar] {
                gtk_widget_set_name(bar, c"hayate-page-scrollbar".as_ptr());
                gtk_widget_set_no_show_all(bar, 1);
                gtk_overlay_add_overlay(overlay, bar);
            }
            gtk_box_pack_start(surface, overlay, 1, 1, 0);
            // GtkRange otherwise applies its own wheel increment over the bar.
            for widget in [surface, scrollbar, horizontal_bar] {
                connect(
                    widget,
                    c"scroll-event",
                    viewport_scroll as *const c_void,
                    callbacks,
                );
            }
            for bar_adjustment in [adjustment, horizontal_adjustment] {
                connect(
                    bar_adjustment.cast(),
                    c"value-changed",
                    adjustment_changed as *const c_void,
                    callbacks,
                );
            }
            connect(canvas, c"draw", draw as *const c_void, callbacks);
            connect(
                canvas,
                c"button-press-event",
                button_press as *const c_void,
                callbacks,
            );
            connect(
                canvas,
                c"button-release-event",
                button_release as *const c_void,
                callbacks,
            );
            connect(
                canvas,
                c"motion-notify-event",
                motion_notify as *const c_void,
                callbacks,
            );
            connect(
                canvas,
                c"leave-notify-event",
                leave_canvas as *const c_void,
                callbacks,
            );
            let index = self.tabs.len() as c_int;
            let ui = if self.notebook.is_null() {
                gtk_box_pack_start(self.page_host, surface, 1, 1, 0);
                gtk_widget_show_all(surface);
                None
            } else {
                Some(tabs::PageWidgets::attach(
                    self.notebook,
                    self.tab_bar.strip(),
                    surface,
                    callbacks,
                    index,
                ))
            };
            self.next_tab += 1;
            let scale = crate::desktop::dpi::page(zoom);
            self.tabs.push(Tab {
                callback_target,
                id: self.next_tab,
                organization,
                ui,
                last_active: Instant::now(),
                discarded: false,
                pending_restore,
                queued_open: false,
                discard_pending: None,
                connection_security: ConnectionSecurity::Unconfirmed,
                permission_document: 0,
                expanded_media: false,
                rtc_host: None,
                rtc_activation: None,
                surface,
                adjustment,
                scrollbar,
                horizontal_bar,
                horizontal_adjustment,
                canvas,
                overlay,
                editor: None,
                input: Default::default(),
                icon_rgba: None,
                discarded_thumbnail: None,
                preview_popover: ptr::null_mut(),
                settings_changed: false,
                settings_dialog_open: false,
                title_width: (18, -1),
                commands,
                views,
                engine,
                console: None,
                title: if pending_restore {
                    url::Url::parse(&committed)
                        .ok()
                        .and_then(|url| url.host_str().map(str::to_owned))
                        .unwrap_or_else(|| "Hayate".to_owned())
                } else {
                    "Hayate".to_owned()
                },
                address: if pending_restore {
                    committed.clone()
                } else {
                    String::new()
                },
                displayed_address: if pending_restore {
                    committed.clone()
                } else {
                    String::new()
                },
                pending_destination: false,
                traversing: false,
                show_home_sites: false,
                home: pending_restore && committed.is_empty(),
                committed,
                local_grant: None,
                site,
                status: String::new(),
                version: 0,
                back: false,
                forward: false,
                viewport: Viewport {
                    width: 1000.0 / scale,
                    height: 700.0 / scale,
                },
                zoom,
                rendered_zoom: zoom,
                rendered_viewport: None,
                rendered_document: (0, 0),
                layout_generation: 0,
                page_height: None,
                page_width: 0.,
                user_scroll: [true; 2],
                scroll_regions: Vec::new(),
                autoscroll: None,
                reported_viewport_offset: Cell::new(None),
                page_background: crate::css::Color(255, 255, 255, 255),
                tile: None,
                tile_zoom: zoom,
                tile_left: 0.,
                paint_left: 0.,
                slow_script: 0,
                refresh_period: 0,
                paint_pending: false,
                paint_dpi: 0,
                paint_sequence: 0,
                first_paint_sequence: 0,
                displayed_paint_sequence: 0,
                paint_key: None,
                engine_online: !pending_restore,
                cancel: None,
                translated: false,
                loading: false,
                jump: None,
                jump_left: None,
                initial_scroll_delta: 0.0,
                restored_scroll,
                hovered_link: None,
                cursor: None,
                find: find::Result::default(),
                selection: find::TextSelection::default(),
                press: None,
                drag_uri: None,
                passwords_enabled: self.modules.passwords,
                credential_draft: None,
            });
            if foreground && !self.notebook.is_null() {
                gtk_notebook_set_current_page(self.notebook, index);
            }
        }
        if let Some(tab) = self.tabs.last_mut() {
            if pending_restore {
                tab.update_tab_label();
            } else {
                if foreground {
                    tab.resize(zoom);
                }
                tab.navigate(action);
            }
        }
        self.update_chrome();
        if focus_address {
            unsafe { gtk_widget_grab_focus(self.address) };
        }
    }

    fn close(&mut self) {
        if let Some(index) = self.current() {
            self.close_at(index);
        }
    }

    fn close_at(&mut self, index: usize) {
        if self.notebook.is_null() {
            return;
        }
        if self.tabs[index].settings_changed && !self.confirm_discard_settings() {
            return;
        }
        self.hide_tab_preview();
        self.dismiss_context_menus();
        self.end_split();
        // GTK otherwise selects the next notebook page, even when its header is hidden.
        if self.modules.tabs
            && self.modules.workspaces
            && self.current() == Some(index)
            && let Some(next) = (index + 1..self.tabs.len())
                .chain((0..index).rev())
                .find(|&other| self.same_workspace(index, other))
        {
            self.select_tab(next);
        }
        self.shown_tab = None;
        let mut tab = self.tabs.remove(index);
        self.site_permissions.forget_tab(tab.id);

        let closed = if tab.address.starts_with("hayate:") {
            restore::SavedTab::closed(&tab.address, tab.zoom, tab.target_scroll())
        } else {
            tab.saved()
        };
        if self.modules.reopen
            && self.modules.tabs
            && !closed.address.is_empty()
            && let Err(error) = self.library.remember_closed(&closed)
        {
            crate::ui_eprintln!(
                "閉じたタブを保存できません: {error}",
                "Could not save closed tabs: {error}"
            );
        }
        unsafe {
            gtk_widget_destroy(tab.tab_ui().header);
            gtk_notebook_remove_page(self.notebook, index as c_int);
        }
        if let Some(engine) = tab.engine.take() {
            engine.retire();
        }
        drop(tab);
        if !self.modules.tabs && self.tabs.len() == 1 {
            // The remaining page may be a suspended or lazily restored tab.
            self.select_tab(0);
            self.sync_modules();
        }
        if self.tabs.is_empty() {
            self.create(String::new());
        } else {
            self.update_chrome();
        }
        self.save_session();
    }

    fn duplicate_tab(&mut self, index: usize) {
        if !self.modules.tabs {
            return;
        }
        let source = &self.tabs[index];
        let tab = restore::SavedTab::closed(&source.committed, source.zoom, source.target_scroll());
        let before = self.tabs.len();
        self.create_tab(tab.address, tab.zoom, Some(tab.scroll));
        if self.tabs.len() > before {
            let organization = self.tabs[index].organization.clone();
            if organization.group.is_some() {
                self.organize_tab(before, organization);
            } else if !organization.pinned {
                self.reorder_tab(before, index + 1);
            }
            self.save_session();
        }
    }

    fn reopen_tab(&mut self) {
        if !(self.modules.reopen && self.modules.tabs) {
            return;
        }
        self.dismiss_context_menus();
        if self.tabs.len() >= self.tab_limit {
            unsafe {
                gtk_label_set_text(
                    self.status,
                    crate::ui!(c"タブ数が上限に達しました。", c"Tab limit reached.").as_ptr(),
                )
            };
            return;
        }
        match self.library.take_closed() {
            Ok(Some((id, tab))) => {
                let before = self.tabs.len();
                self.create_tab(tab.address.clone(), tab.zoom, Some(tab.scroll));
                if self.tabs.len() > before {
                    self.save_session();
                } else if let Err(error) = self.library.return_closed(id, &tab) {
                    crate::ui_eprintln!(
                        "閉じたタブを保存し直せません: {error}",
                        "Could not update closed tabs: {error}"
                    );
                }
            }
            Ok(None) => {
                if let Some(index) = self.current() {
                    self.tabs[index].status =
                        crate::ui!("復元できるタブがありません。", "No tabs to restore.")
                            .to_owned();
                    self.update_chrome();
                }
            }
            Err(error) => crate::ui_eprintln!(
                "閉じたタブを取得できません: {error}",
                "Could not retrieve closed tabs: {error}"
            ),
        }
    }

    fn start_frame_clock(&mut self) {
        if self.last_frame_poll.is_none() {
            self.last_frame_poll = Some(Instant::now());
            unsafe { gtk_widget_add_tick_callback(self.window, frame_tick, self.callbacks, None) };
        }
    }

    fn select_tab(&mut self, index: usize) {
        if self.notebook.is_null() {
            return;
        }
        self.end_split();
        self.dismiss_context_menus();
        if let Some(previous) = self.current().filter(|&previous| previous != index) {
            self.tabs[previous].stop_autoscroll();
        }
        if index < self.tabs.len() {
            self.tabs[index].last_active = Instant::now();
            self.tabs[index].discard_pending = None;
            if self.tabs[index].discarded || self.tabs[index].pending_restore {
                let action = Action::Address(
                    self.tabs[index].committed.clone(),
                    self.tabs[index].restored_scroll,
                );
                self.restart_tab_engine(index, action);
            } else {
                let _ = self.tabs[index].commands.send(Command::Resume);
            }
            unsafe { gtk_notebook_set_current_page(self.notebook, index as c_int) };
            self.tabs[index].update_pointer();
            // Start refilling the foreground viewport immediately, even when
            // the page's script thread is still busy.
            self.tabs[index].request_paint(self.tab_bar.is_resizing());
            if self.tabs[index].paint_pending {
                self.start_frame_clock();
            }
            self.update_chrome();
        }
    }

    fn cycle_tab(&mut self, reverse: bool) {
        if let Some(index) = self.current() {
            let count = self.tabs.len();
            if let Some(next) = (1..count)
                .map(|offset| (index + if reverse { count - offset } else { offset }) % count)
                .find(|&next| self.same_workspace(index, next))
            {
                self.select_tab(next);
            }
        }
    }

    fn select_numbered_tab(&mut self, number: usize) {
        let Some(active) = self.current() else { return };
        let mut visible = (0..self.tabs.len()).filter(|&index| self.same_workspace(active, index));
        let target = if number == 9 {
            visible.next_back()
        } else {
            visible.nth(number - 1)
        };
        if let Some(index) = target {
            self.select_tab(index);
        }
    }

    fn open_tab_search(&mut self) {
        self.search_tabs("");
    }

    fn toggle_tab_search(&mut self) {
        if !self
            .tab_search
            .as_ref()
            .is_some_and(tab_search::Widgets::close_if_open)
        {
            self.open_tab_search();
        }
    }

    fn open_browser_menu(&mut self) {
        if !self.modules.menu {
            self.open_settings();
            return;
        }
        if self.menu_widgets.popover.is_null() {
            unsafe {
                self.menu_widgets.build(self.callbacks);
            }
            self.menu_widgets.configure(self.modules);
            if let Some(index) = self.current() {
                let zoom = self.tabs[index].zoom;
                unsafe {
                    gtk_button_set_label(
                        self.menu_widgets.zoom_reset,
                        ctext(&format!("{zoom}%")).as_ptr(),
                    );
                }
            }
        }
        if !self.menu_widgets.close_if_open() {
            self.dismiss_popovers();
            self.menu_widgets
                .show(self.window, self.library_widgets.bar_visible());
        }
    }

    fn toggle_downloads(&mut self) {
        if !(self.modules.downloads || self.downloads.active()) {
            return;
        }
        if !self.downloads.close_if_open() {
            self.dismiss_popovers();
            self.downloads.show();
        }
    }

    fn search_tabs(&mut self, query: &str) {
        if !(self.modules.tabs && self.modules.tab_search) {
            return;
        }
        self.dismiss_popovers();
        let active = self.current().map(|index| self.tabs[index].id);
        let anchor = self.tab_bar.search_button();
        let search = self.tab_search.get_or_insert_with(|| unsafe {
            let search = tab_search::Widgets::new(anchor);
            search.connect(self.callbacks);
            search
        });
        search.show(self.window, &self.tabs, active, query);
    }

    fn toggle_bookmarks_bar(&mut self) {
        if !self.modules.bookmarks {
            return;
        }
        let mut settings = Settings::load();
        let home = self.current().is_some_and(|index| self.tabs[index].home);
        settings.bookmarks_bar = match (self.library_widgets.bar_visible(), home) {
            (false, _) => BookmarksBar::Always,
            (true, false) => BookmarksBar::Home,
            (true, true) => BookmarksBar::Never,
        };
        settings.save();
        self.bookmarks_bar = settings.bookmarks_bar;
        self.sync_modules();
        self.library_refresh();
        self.update_chrome();
    }

    fn copy_page_address(&self) {
        if let Some(page) = self.current_library_page() {
            context_menu::copy_text(self.address, &page.url);
        }
    }

    fn change_zoom(&mut self, direction: i8) {
        if !(self.modules.zoom) {
            return;
        }
        let Some(index) = self.current() else { return };
        let tab = &mut self.tabs[index];
        let zoom = match direction {
            1 => ZOOM_LEVELS.iter().copied().find(|&level| level > tab.zoom),
            -1 => ZOOM_LEVELS
                .iter()
                .rev()
                .copied()
                .find(|&level| level < tab.zoom),
            _ => Some(self.default_zoom),
        };
        if let Some(zoom) = zoom {
            self.set_zoom(index, zoom, direction == 0);
        }
    }

    fn set_zoom(&mut self, index: usize, zoom: u16, reset: bool) {
        let tab = &mut self.tabs[index];
        if let Some(site) = tab.site.clone() {
            self.library
                .queue_site_zoom(&site, (!reset).then_some(zoom));
            for other in &mut self.tabs {
                if other.site.as_deref() == Some(site.as_str()) {
                    other.resize(zoom);
                }
            }
        } else {
            tab.resize(zoom);
        }
        self.update_chrome();
    }

    fn reload_or_stop(&mut self) {
        if self.current().is_some_and(|index| self.tabs[index].loading) {
            self.stop();
        } else {
            self.navigate(Action::Reload);
        }
    }

    fn link_action(&self, target: url::Url, source: url::Url) -> Option<Action> {
        if target.scheme() != "file" {
            return Some(Action::Link(target, source));
        }
        if source.scheme() != "file" || target.host().is_some() {
            return None;
        }
        unsafe {
            let shell = modal::Dialog::new(
                self.window,
                crate::ui!(c"ローカルファイルを開きますか？", c"Open local file?"),
            );
            shell.button(crate::ui!(c"キャンセル", c"Cancel"), -6);
            shell.button(crate::ui!(c"開く", c"Open"), -3);
            shell.default(-6);
            let label = gtk_label_new(ctext(target.as_str()).as_ptr());
            gtk_label_set_line_wrap(label, 1);
            gtk_box_pack_start(shell.content, label, 1, 1, 12);
            let response = shell.run();
            gtk_widget_destroy(shell.widget);
            (response == -3).then(|| local_file::open(Some(target), false))
        }
    }

    fn confirm_discard_settings(&self) -> bool {
        unsafe {
            let shell = modal::Dialog::new(
                self.window,
                crate::ui!(
                    c"設定の変更を破棄しますか？",
                    c"Discard changes to settings?"
                ),
            );
            let dialog = shell.widget;
            shell.button(crate::ui!(c"編集を続ける", c"Keep editing"), -6);
            shell.destructive(crate::ui!(c"変更を破棄", c"Discard changes"), -3);
            shell.default(-6);
            let message = gtk_label_new(
                crate::ui!(
                    c"まだ保存していない設定の変更があります。",
                    c"You have unsaved settings."
                )
                .as_ptr(),
            );
            gtk_label_set_line_wrap(message, 1);
            gtk_widget_set_margin_start(message, 16);
            gtk_widget_set_margin_end(message, 16);
            gtk_widget_set_margin_top(message, 14);
            gtk_widget_set_margin_bottom(message, 14);
            gtk_box_pack_start(shell.content, message, 1, 1, 0);
            let response = shell.run();
            gtk_widget_destroy(dialog);
            response == -3
        }
    }

    fn may_close_window(&self) -> bool {
        !self.tabs.iter().any(|tab| tab.settings_changed) || self.confirm_discard_settings()
    }

    fn navigate(&mut self, action: Action) {
        match &action {
            Action::Back | Action::Forward if !self.modules.navigation => return,
            Action::Reload | Action::ReloadUncached if !self.modules.reload => return,
            Action::InstallExtension(..)
                if !self.modules.extensions || !self.modules.extension_store =>
            {
                return;
            }
            _ => {}
        }
        let Some(index) = self.current() else { return };
        if self.tabs[index].settings_changed && !self.confirm_discard_settings() {
            self.shown_address = None;
            self.update_address();
            return;
        }
        self.dismiss_context_menus();
        if matches!(action, Action::Back)
            && self.tabs[index].pending_destination
            && !self.tabs[index].traversing
        {
            self.stop();
            return;
        }
        if !self.tabs[index].engine_online || self.tabs[index].commands.is_closed() {
            self.restart_tab_engine(index, action);
        } else {
            self.tabs[index].navigate(action);
        }
        self.update_chrome();
    }

    fn can_request_discard(&self, index: usize) -> bool {
        let tab = &self.tabs[index];
        self.modules.tabs
            && self.current() != Some(index)
            && !self.split.is_some_and(|split| split.contains(tab.id))
            && !self.downloads.active()
            && !tab.settings_changed
            && !tab.discarded
            && tab.engine_online
            && !tab.loading
            && tab.discard_pending.is_none()
    }

    fn request_discard(&mut self, index: usize, manual: bool) {
        if !self.can_request_discard(index) {
            return;
        }
        let tab = &mut self.tabs[index];
        tab.last_active = Instant::now();
        if tab
            .commands
            .send(Command::PrepareDiscard {
                version: tab.version,
            })
            .is_ok()
        {
            tab.discard_pending = Some(DiscardRequest {
                version: tab.version,
                manual,
            });
        }
    }

    fn can_detach_tab(&self, index: usize) -> bool {
        if self.split.is_some() || !self.modules.windows || !self.modules.tabs {
            return false;
        }
        let tab = &self.tabs[index];
        !self.downloads.active()
            && tab.discard_pending.is_none()
            && self.site_permissions.can_move_tab(tab.id)
            && (tab.discarded || tab.pending_restore || tab.engine_online)
    }

    fn sibling_window(&self) -> Option<OpenWindow> {
        let library = match open_library(self.profile.as_deref()) {
            Ok(library) => library,
            Err(error) => {
                unsafe { gtk_label_set_text(self.status, ctext(&error.to_string()).as_ptr()) };
                return None;
            }
        };
        let size = unsafe {
            let (mut width, mut height) = (0, 0);
            gtk_window_get_size(self.window, &mut width, &mut height);
            (width, height)
        };
        let new_window = unsafe {
            make_window(
                self.profile.clone(),
                self.extension_profile.clone(),
                Arc::clone(&self.cookies),
                Arc::clone(&self.private_storage),
                library,
                None,
                self.style_provider,
                size,
            )
        };
        Some(new_window)
    }

    fn request_detach_tab(&mut self, index: usize) {
        self.sync_settings();
        if !self.can_detach_tab(index) {
            return;
        }
        let Some(new_window) = self.sibling_window() else {
            return;
        };
        let find =
            (self.current() == Some(index) && self.find_open).then(|| self.find_query.clone());
        self.dismiss_popovers();
        let mut tab = self.tabs.remove(index);
        tab.stop_autoscroll();
        tab.press = None;
        tab.drag_uri = None;
        let focus = tab
            .editor
            .as_ref()
            .and_then(|editor| {
                (unsafe { gtk_window_get_focus(self.window) } == editor.widget)
                    .then_some(editor.widget)
            })
            .unwrap_or(tab.canvas);

        // GTK containers own their children. Retain both widgets during the move.
        unsafe {
            g_object_ref(tab.tab_ui().slot.cast());
            g_object_ref(tab.tab_ui().header.cast());
            gtk_notebook_remove_page(self.notebook, index as c_int);
            gtk_container_remove(self.tab_bar.strip(), tab.tab_ui().header);
        }
        tab.callback_target
            .0
            .replace(Rc::downgrade(&new_window.state));
        {
            let mut destination = new_window.state.borrow_mut();
            self.site_permissions
                .move_tab(tab.id, &mut destination.site_permissions);
            destination.next_tab = tab.id;
            let (surface, header) = (tab.tab_ui().slot, tab.tab_ui().header);
            destination.tabs.push(tab);
            unsafe {
                gtk_notebook_append_page(destination.notebook, surface, ptr::null_mut());
                gtk_box_pack_start(destination.tab_bar.strip(), header, 0, 0, 0);
                gtk_box_reorder_child(destination.tab_bar.strip(), header, 0);
                g_object_unref(surface.cast());
                g_object_unref(header.cast());
                gtk_notebook_set_current_page(destination.notebook, 0);
            }
            if let Some(query) = find
                && destination.modules.find
            {
                let entry = destination.ensure_find().entry;
                destination.find_open = true;
                destination.find_query = query;
                unsafe {
                    gtk_entry_set_text(entry, ctext(&destination.find_query).as_ptr());
                }
                destination.shown_tab = Some(destination.next_tab);
            }
            if destination.tabs[0].discarded {
                destination.select_tab(0);
            }
            destination.fit_tab_titles();
        }
        unsafe {
            show_window(&new_window.state);
            let mut destination = new_window.state.borrow_mut();
            destination.update_chrome();
            gtk_window_present(destination.window);
            gtk_widget_grab_focus(focus);
        }
        WINDOWS.with(|windows| windows.borrow_mut().push(new_window));

        if self.tabs.is_empty() {
            self.create(String::new());
        } else {
            self.update_chrome();
            self.fit_tab_titles();
        }
        if let Some(search) = &mut self.tab_search
            && search.visible()
        {
            search.refresh(&self.tabs);
        }
        self.save_session();
    }

    fn discard_tab(&mut self, index: usize) {
        if !self.modules.tabs || self.current() == Some(index) || self.downloads.active() {
            let _ = self.tabs[index].commands.send(Command::Resume);
            return;
        }
        let tab = &mut self.tabs[index];
        tab.restored_scroll = Some(tab.scroll());
        tab.cancel();
        tab.version += 1;
        if let Some(engine) = tab.engine.take() {
            engine.retire();
        }
        tab.engine_online = false;
        tab.commands = engine::Tab::dormant(Arc::clone(&self.cookies));
        tab.views = mpsc::channel().1;
        tab.discarded = true;
        if std::env::var_os("HAYATE_TAB_TRACE_TITLE").is_some() {
            eprintln!("tab-trace {} sleep", tab.id);
        }
        tab.discarded_thumbnail = tab
            .live_thumbnail()
            .or_else(|| tab.discarded_thumbnail.take());
        tab.tile = None;
        tab.slow_script = 0;
        tab.page_height = None;
        tab.page_width = 0.;
        tab.status = crate::ui!(
            "休止中 — 選択すると復元します。",
            "Suspended — Select to restore."
        )
        .into();
        unsafe {
            gtk_style_context_add_class(
                gtk_widget_get_style_context(tab.tab_ui().header),
                c"discarded".as_ptr(),
            );
        }
        tab.update_tab_label();
    }

    fn start_tab_engine(
        &mut self,
        zoom: u16,
    ) -> std::io::Result<(engine::Client, engine::Tab, mpsc::Receiver<engine::Update>)> {
        let mut engine = match self
            .spare_engine
            .take()
            .filter(|(engine, _)| !engine.is_closed())
        {
            Some((engine, _)) => engine,
            None => engine::Client::start_with_cookies(
                self.extension_profile.as_deref(),
                Arc::clone(&self.cookies),
                Arc::clone(&self.private_storage),
            )?,
        };
        self.next_spare = self
            .prewarm_tabs
            .then(|| Instant::now() + Duration::from_millis(250));
        let (commands, views) = engine.open(zoom)?;
        let _ = commands.send(Command::DisplayRequirements(site_ui::display_requirements(
            self.window,
        )));
        let _ = commands.send(Command::Diagnostics(
            self.modules.diagnostics && !is_private(),
        ));
        if self.modules.preload && !is_private() {
            let _ = commands.send(Command::Preload(true));
        }
        Ok((engine, commands, views))
    }

    fn restart_tab_engine(&mut self, index: usize, action: Action) {
        let (engine, commands, views) = match self.start_tab_engine(self.tabs[index].zoom) {
            Ok(session) => session,
            Err(error) => {
                // Do not retry a failed process spawn on every GTK tick.
                let tab = &mut self.tabs[index];
                tab.queued_open = false;
                tab.pending_restore = false;
                tab.status = error.to_string();
                tab.update_tab_label();
                return;
            }
        };
        if self.tabs[index].rtc_host.is_some() {
            self.end_rtc_capture_for_tab(self.tabs[index].id);
        }
        let tab = &mut self.tabs[index];
        self.site_permissions.forget_tab(tab.id);
        tab.cancel();
        tab.rtc_host = None;
        tab.rtc_activation = None;
        tab.permission_document = 0;
        tab.pending_restore = false;
        if std::mem::take(&mut tab.queued_open) {
            tab.update_tab_label();
        }
        tab.commands = commands;
        tab.views = views;
        tab.console = None;
        if let Some(previous) = tab.engine.replace(engine) {
            previous.retire();
        }
        tab.slow_script = 0;
        tab.engine_online = true;
        tab.discarded = false;
        tab.last_active = Instant::now();
        tab.discard_pending = None;
        if let Some(ui) = &tab.ui {
            unsafe {
                gtk_style_context_remove_class(
                    gtk_widget_get_style_context(ui.header),
                    c"discarded".as_ptr(),
                );
            }
        }
        tab.paint_key = None;
        tab.refresh_period = 0;
        tab.paint_pending = false;
        tab.first_paint_sequence = tab.paint_sequence + 1;
        tab.tile = None;
        tab.back = false;
        tab.forward = false;
        tab.find = find::Result::default();
        tab.show_editor(None, tab.callback_target.pointer());
        let _ = tab.commands.send(Command::Resize {
            viewport: tab.viewport,
            zoom: tab.zoom,
            scroll: tab.scroll(),
        });
        let action = match action {
            action @ (Action::Address(_, _) | Action::Local(..)) => action,
            _ => {
                let address = if tab.committed.is_empty() {
                    &tab.address
                } else {
                    &tab.committed
                };
                Action::Address(address.clone(), Some(tab.scroll()))
            }
        };
        tab.navigate(action);
    }

    fn go(&mut self) {
        let text = unsafe { gtk_entry_get_text(self.address) };
        if !text.is_null() {
            let value = unsafe { CStr::from_ptr(text) }
                .to_string_lossy()
                .into_owned();
            self.go_value(value);
        }
    }

    fn go_value(&mut self, value: String) {
        let input = value.trim();
        let (command, query) = input.split_once(char::is_whitespace).unwrap_or((input, ""));
        if matches!(command, "@bookmarks" | "@history" | "@tabs") {
            self.shown_address = None;
            self.update_chrome();
        }
        match command {
            "@bookmarks" | "@history" => {
                self.dismiss_popovers();
                self.show_library(command == "@history", query.trim());
            }
            "@tabs" => self.search_tabs(query.trim()),
            _ => {
                if let Some(index) = self.current() {
                    unsafe { gtk_widget_grab_focus(self.tabs[index].canvas) };
                }
                self.navigate(local_file::input(value, false));
            }
        }
    }

    fn ensure_find(&mut self) -> &find_ui::Widgets {
        self.find_widgets.get_or_insert_with(|| unsafe {
            let widgets = find_ui::Widgets::new();
            gtk_box_pack_start(self.layout, widgets.bar, 0, 0, 0);
            gtk_box_reorder_child(self.layout, self.content, -1);
            widgets.connect(self.callbacks);
            gtk_widget_show_all(widgets.bar);
            widgets
        })
    }

    fn find_selection(&mut self) {
        if self.modules.find
            && let Some(index) = self.current()
            && (!self.find_open || unsafe { gtk_widget_has_focus(self.tabs[index].canvas) != 0 })
            && let Some(query) = find_ui::selection_query(&self.tabs[index].selection.text)
        {
            self.find_query = query.to_owned();
            let entry = self.ensure_find().entry;
            unsafe { gtk_entry_set_text(entry, ctext(&self.find_query).as_ptr()) };
        }
        self.open_find();
    }

    fn open_find(&mut self) {
        if !self.modules.find {
            return;
        }
        self.find_open = true;
        let widgets = self.ensure_find();
        unsafe {
            gtk_widget_set_visible(widgets.bar, 1);
            gtk_widget_grab_focus(widgets.entry);
            gtk_editable_select_region(widgets.entry, 0, -1);
        }
        self.step_find(find::Direction::Current);
    }

    fn close_find(&mut self) {
        self.find_open = false;
        let Some(widgets) = &mut self.find_widgets else {
            return;
        };
        widgets.update(None);
        let bar = widgets.bar;
        if let Some(index) = self.current() {
            let tab = &self.tabs[index];
            let _ = tab
                .commands
                .send(Command::Find(String::new(), find::Direction::Current));
            unsafe {
                let focus = gtk_window_get_focus(self.window);
                if focus.is_null() || gtk_widget_is_ancestor(focus, bar) != 0 {
                    gtk_widget_grab_focus(tab.canvas);
                }
                gtk_widget_queue_draw(tab.canvas);
            }
        }
        unsafe { gtk_widget_set_visible(bar, 0) };
    }

    fn find_changed(&mut self) {
        let Some(widgets) = &self.find_widgets else {
            return;
        };
        self.find_query = unsafe { read_c_string(gtk_entry_get_text(widgets.entry)) };
        self.step_find(find::Direction::Current);
    }

    fn step_find(&self, direction: find::Direction) {
        if self.find_open
            && let Some(index) = self.current()
        {
            let tab = &self.tabs[index];
            let _ = tab
                .commands
                .send(Command::Find(self.find_query.clone(), direction));
        }
    }

    fn toggle_fullscreen(&mut self) {
        if !self.fullscreen && !self.modules.fullscreen {
            return;
        }
        self.fullscreen = !self.fullscreen;
        unsafe {
            if self.fullscreen {
                gtk_window_fullscreen(self.window);
            } else {
                gtk_window_unfullscreen(self.window);
            }
        }
    }

    fn stop(&mut self) {
        let Some(index) = self.current() else { return };
        let tab = &mut self.tabs[index];
        if tab.cancel.is_some() {
            tab.cancel();
            tab.version += 1;
            tab.address.clone_from(&tab.displayed_address);
            let _ = tab.commands.send(Command::Stop(tab.version));
            tab.status = crate::ui!("読み込みを停止しました。", "Loading stopped.").to_string();
        }
        self.update_chrome();
    }

    fn hide_tab_preview(&mut self) {
        if let Some((id, _)) = self.tab_hover.take()
            && let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id)
            && !tab.preview_popover.is_null()
        {
            unsafe { gtk_widget_destroy(tab.preview_popover) };
            tab.preview_popover = ptr::null_mut();
        }
    }

    fn update_tab_preview(&mut self) {
        const PRELIGHT: c_uint = 1 << 1;
        let panels = [
            self.tab_search
                .as_ref()
                .map_or(ptr::null_mut(), |search| search.popover),
            self.library_widgets.popover,
            self.menu_widgets.popover,
            self.extension_widgets.popover,
            self.downloads.panel,
            self.site_popover,
        ];
        let blocked = self.fullscreen
            || unsafe { gtk_widget_has_focus(self.address) != 0 }
            || panels
                .into_iter()
                .any(|panel| !panel.is_null() && unsafe { gtk_widget_get_visible(panel) != 0 });
        let hovered = (!blocked)
            .then(|| {
                self.tabs.iter().position(|tab| unsafe {
                    gtk_widget_get_state_flags(tab.tab_ui().selector) & PRELIGHT != 0
                })
            })
            .flatten();
        let id = hovered.map(|index| self.tabs[index].id);
        if self.tab_hover.map(|(id, _)| id) != id {
            self.hide_tab_preview();
            self.tab_hover = id.map(|id| (id, Instant::now()));
        }
        if let Some((_, since)) = self.tab_hover
            && since.elapsed() >= Duration::from_millis(550)
            && let Some(index) = hovered
            && self.tabs[index].preview_popover.is_null()
        {
            self.tabs[index].show_preview();
        }
    }

    fn fit_downloads_button(&self) {
        if self.downloads.button.is_null() {
            return;
        }
        let width = unsafe { gtk_widget_get_allocated_width(self.window) };
        let threshold = if self.show_tabs() { 540 } else { 850 };
        let visible = (self.modules.downloads
            && (width >= dpi::px(threshold) || !self.modules.menu))
            || self.downloads.active();
        unsafe {
            if (gtk_widget_get_visible(self.downloads.button) != 0) != visible {
                self.downloads.popdown();
                gtk_widget_set_visible(self.downloads.button, visible.into());
                let anchor = if visible {
                    self.downloads.button
                } else {
                    self.menu_widgets.button
                };
                gtk_popover_set_relative_to(self.downloads.panel, anchor);
            }
        }
    }

    fn agent_width_limit(&self) -> u16 {
        let window_width = dpi::logical(unsafe { gtk_widget_get_allocated_width(self.window) });
        (window_width - 48).clamp(290, 520) as u16
    }

    fn fit_tab_titles(&mut self) {
        if !self.show_tabs() {
            return;
        }
        const PINNED_WIDTH: c_int = 96;
        let vertical = self.tab_bar.position() != crate::browser::settings::TabBarPosition::Top;
        let horizontal = c_int::from(self.horizontal_tab_width);
        for tab in &mut self.tabs {
            let resizable = !vertical && !tab.organization.pinned;
            unsafe { gtk_widget_set_visible(tab.tab_ui().resize_handle, resizable.into()) };
            let (chars, width) = if vertical {
                (((c_int::from(self.vertical_tab_width) - 92) / 9).max(5), -1)
            } else {
                let width = if tab.organization.pinned {
                    PINNED_WIDTH
                } else {
                    horizontal
                };
                (((width - 63) / 9).max(3), width)
            };
            if tab.title_width != (chars, width) {
                unsafe {
                    gtk_label_set_width_chars(tab.tab_ui().label, chars.min(4));
                    gtk_label_set_max_width_chars(tab.tab_ui().label, chars);
                    gtk_widget_set_size_request(tab.tab_ui().header, dpi::px(width), -1);
                }
                tab.title_width = (chars, width);
            }
        }
    }

    fn poll(&mut self) {
        self.library.flush_site_zoom(false);
        tab_bar::poll_sidebar_resize(self);
        self.updates.poll(
            self.window,
            self.callbacks,
            self.modules.updates,
            self.modules.update_notifications,
        );
        if self.spare_engine.as_ref().is_some_and(|(engine, created)| {
            engine.is_closed() || created.elapsed() > Duration::from_secs(120)
        }) {
            self.spare_engine.take();
        }
        // Starting the Windows sandbox runs synchronously on the GTK thread.
        // Give the visible page its first paint before preparing another worker.
        if self.next_spare.is_some_and(|when| Instant::now() >= when)
            && self.current().is_some_and(|i| {
                let tab = &self.tabs[i];
                tab.tile.is_some() && !tab.loading
            })
        {
            self.next_spare = None;
            if self.spare_engine.is_none() {
                if let Ok(engine) = engine::Client::start_with_cookies(
                    self.extension_profile.as_deref(),
                    Arc::clone(&self.cookies),
                    Arc::clone(&self.private_storage),
                ) {
                    self.spare_engine = Some((engine, Instant::now()));
                }
            }
        }

        if Instant::now() >= self.next_settings_check {
            self.next_settings_check = Instant::now() + Duration::from_millis(400);
            self.sync_settings();
        }
        let mut visits = Vec::new();
        let mut new_tabs = Vec::new();
        let mut context = None;
        let mut tab_labels_changed = false;
        let mut page_source = None;

        let mut open_clear_data = false;
        let mut site_requests = Vec::new();
        let mut rtc_batch = Vec::new();
        let mut permission_refresh = std::collections::HashSet::new();
        let mut discard_tabs = Vec::new();
        let mut discard_denied = false;
        let current = self.current();
        if let Some(index) = current
            && self.tabs[index].pending_restore
        {
            self.select_tab(index);
        }
        // One recently hidden tab may keep its completed UI snapshot during
        // rapid back-and-forth switches. Worker buffers are released immediately.
        let recent = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(index, tab)| Some(*index) != current && tab.tile.is_some())
            .max_by_key(|(_, tab)| tab.last_active)
            .filter(|(_, tab)| tab.last_active.elapsed() < Duration::from_millis(500))
            .map(|(index, _)| index);
        for (index, tab) in self.tabs.iter_mut().enumerate() {
            if let Some(panel) = &tab.console {
                panel.refresh(tab.version, &tab.commands);
            }
            if tab.pending_restore || tab.discarded {
                continue;
            }
            if current == Some(index) {
                tab.last_active = Instant::now();
                tab.apply_jump();
                if let Some(scroll) = &mut tab.autoscroll {
                    let origin = scroll.origin();
                    let delta = scroll.step(Instant::now());
                    if delta != [0.0; 2] {
                        tab.scroll_at(origin, delta);
                    }
                }
            }
            let displayed =
                current == Some(index) || self.split.is_some_and(|pair| pair.contains(tab.id));
            let period = if displayed { self.frame_period } else { 0 };
            let hiding = period == 0 && tab.refresh_period != 0;
            if tab.engine_online && period != tab.refresh_period {
                tab.refresh_period = period;
                let _ = tab.commands.send(Command::RefreshPeriod(period));
            }
            if !displayed {
                if recent == Some(index)
                    && !tab.paint_pending
                    && tab.paint_key.is_some()
                    && tab.displayed_paint_sequence >= tab.first_paint_sequence
                    && tab
                        .tile
                        .as_ref()
                        .is_some_and(|tile| tile.pixels.capacity() <= 8 * 1024 * 1024)
                {
                    if hiding {
                        tab.commands.release_paint();
                    }
                } else {
                    tab.release_paint();
                }
            }
            // Return to GTK even when an engine continuously publishes views.
            let poll_started = Instant::now();
            for update in 0..32 {
                if update > 0 && poll_started.elapsed() >= Duration::from_millis(3) {
                    break;
                }
                let mut view = match tab.views.try_recv() {
                    Ok(engine::Update::View(view)) => *view,
                    Ok(engine::Update::SlowScript(serial)) => {
                        tab.slow_script = serial;
                        continue;
                    }
                    Ok(engine::Update::PaintStale(sequence)) => {
                        if sequence == tab.paint_sequence {
                            tab.paint_pending = false;
                            tab.first_paint_sequence = sequence + 1;
                            tab.paint_key = None;
                        }
                        continue;
                    }
                    Ok(engine::Update::Paint { sequence, tile }) => {
                        if sequence != tab.paint_sequence || !tab.paint_pending {
                            continue;
                        }
                        tab.paint_pending = false;
                        match tile {
                            Ok((tile, damage)) => {
                                tab.accept_tile(sequence, tile, damage, self.tab_bar.is_resizing())
                            }
                            Err(error) if sequence == tab.paint_sequence => tab.status = error,
                            _ => {}
                        }
                        continue;
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        tab.engine_stopped();
                        break;
                    }
                };
                // Check the store on the next UI tick after an internal settings edit.
                // Other windows continue using the low-frequency profile watcher.
                if !view.settings_changed
                    && (view.url.starts_with("hayate:settings")
                        || view.url.starts_with("hayate:modules"))
                {
                    self.next_settings_check = Instant::now();
                }
                if let Some(ready) = view.discard_ready.take() {
                    let request = tab.discard_pending.take().filter(|request| {
                        request.version == view.version && view.version == tab.version
                    });
                    if ready && !displayed && !tab.loading && request.is_some() {
                        discard_tabs.push(index);
                    } else {
                        let _ = tab.commands.send(Command::Resume);
                        discard_denied |= request.is_some_and(|request| request.manual);
                    }
                }
                if let Some((request, error)) = view.data_cleared.take()
                    && let Some(dialog) = &mut self.data_dialog
                {
                    dialog.complete(tab.id, request, error);
                }
                if view.version == tab.version
                    && view.committed
                    && view.url == "hayate:settings?clear_data=1"
                {
                    open_clear_data = true;
                }
                if view.version == tab.version
                    && self.modules.downloads
                    && let Some(download) = view.download.take()
                {
                    self.downloads.enqueue(download);
                }
                if view.version == tab.version
                    && let Some(tab) = view.new_tab.take()
                {
                    new_tabs.push((index, tab));
                }
                if view.version == tab.version
                    && view.visit
                    && let Some(page) = library::Page::new(&view.url, &view.title)
                {
                    visits.push(page);
                }
                if view.version == tab.version
                    && current == Some(index)
                    && let Some(menu) = view.context_menu.take()
                {
                    context = Some((tab.id, menu));
                }
                if view.version == tab.version
                    && current == Some(index)
                    && let Some(text) = view.page_source.take()
                {
                    page_source = Some(text);
                }
                if view.version == tab.version
                    && let Some(panel) = &tab.console
                    && let Some((serial, text)) = view.inspection.take()
                {
                    panel.inspected(view.version, serial, text);
                }
                if self.agent.get().is_some()
                    && let Some(signal) = view.agent.take()
                {
                    self.agent.page_reply(tab.id, signal);
                }
                let search =
                    (self.find_open && current == Some(index)).then_some(self.find_query.as_str());
                if view.version == tab.version && view.focus_chrome && current == Some(index) {
                    unsafe { gtk_widget_grab_focus(self.address) };
                }
                tab_labels_changed |= view.version == tab.version
                    && (view.title != tab.title
                        || view.url != tab.address
                        || (view.tab_icon.is_some() || view.committed || !view.loading)
                            && view.tab_icon != tab.icon_rgba);
                let mut new_zoom = None;
                if view.version == tab.version && view.committed {
                    let site = library::site_origin(&view.url);
                    if tab.credential_draft.as_ref().is_some_and(|draft| {
                        site.as_deref() != Some(draft.credential.origin.as_str())
                    }) {
                        tab.credential_draft = None;
                    }
                    if tab.site != site {
                        let stored_zoom = site.as_deref().and_then(|site| {
                            self.library.site_zoom(site).unwrap_or_else(|error| {
                                crate::ui_eprintln!(
                                    "サイトの倍率を読み込めません: {error}",
                                    "Could not load site zoom: {error}"
                                );
                                None
                            })
                        });
                        new_zoom = Some(stored_zoom.unwrap_or(self.default_zoom));
                        tab.site = site;
                    }
                }
                let accepted = view.version == tab.version;
                if accepted {
                    tab.expanded_media = view.expanded_media;
                }
                let mut rtc_requests = std::mem::take(&mut view.rtc_requests);
                if accepted {
                    let key = (view.version, view.document_id);
                    if tab.rtc_host.as_ref().is_some_and(|(_, d, _)| *d != key.1) {
                        tab.rtc_host = None;
                        tab.rtc_activation = None;
                    } else if let Some((v, _, _)) = tab.rtc_host.as_mut() {
                        *v = key.0;
                    }
                    let allowed = self.modules.webrtc
                        && !rtc_requests.is_empty()
                        && crate::browser::rtc_document::configured_origin().is_some_and(|o| {
                            url::Url::parse(&view.url)
                                .is_ok_and(|u| u.origin().ascii_serialization() == o)
                        });
                    if allowed {
                        for raw in rtc_requests.drain(..).take(4) {
                            rtc_batch.push((tab.id, key, raw));
                        }
                    }
                }
                let requests = std::mem::take(&mut view.site_permission_requests);
                let permission_commit =
                    view.committed || view.document_id != tab.permission_document;
                if accepted
                    && view.home
                    && self.modules.frequent
                    && view.show_home_sites
                    && !is_private()
                    && (!tab.show_home_sites || view.document_id != tab.permission_document)
                {
                    let sites = self.library.frequent_sites().unwrap_or_default();
                    let _ = tab
                        .commands
                        .send(Command::HomeSites(view.document_id, sites));
                }
                tab.accept(view, tab.callback_target.pointer(), search);
                if accepted && let Some(target) = site_ui::Target::for_tab(tab) {
                    if permission_commit {
                        permission_refresh.insert(target.origin.clone());
                    }
                    site_requests.extend(
                        requests
                            .into_iter()
                            .map(|request| (target.clone(), request)),
                    );
                }
                if let Some(zoom) = new_zoom {
                    tab.resize(zoom);
                }
            }
        }
        let expanded = current
            .and_then(|i| self.tabs.get(i))
            .is_some_and(|tab| tab.expanded_media);
        if expanded && !self.fullscreen && self.modules.fullscreen {
            self.toggle_fullscreen();
            self.media_fullscreen = true;
        } else if !expanded && self.media_fullscreen {
            if self.fullscreen {
                self.toggle_fullscreen();
            }
            self.media_fullscreen = false;
        }
        // A capability lookup is restricted to this desktop/profile, the exact
        // opted-in top-level origin, and live worker/document generations. Only a
        // caller already possessing the full gathered SDP (incl. credentials)
        // can request the matching endpoint. No discovery or enumeration API.
        if let Some(origin) = crate::browser::rtc_document::configured_origin() {
            for (tab_id, (version, document), raw) in rtc_batch {
                let live = |t: &Tab, v: u64, d: u64| {
                    t.version == v
                        && t.permission_document == d
                        && !t.discarded
                        && !t.commands.is_closed()
                        && url::Url::parse(&t.address)
                            .is_ok_and(|u| u.origin().ascii_serialization() == origin)
                };
                let Some(req) = crate::browser::rtc_wire::Request::decode(&raw) else {
                    continue;
                };
                let allowed =
                    if let crate::browser::rtc_wire::Operation::Remote(desc) = &req.operation {
                        self.tabs.iter().find_map(|t| {
                            let (v, d, h) = t.rtc_host.as_ref()?;
                            if !live(t, *v, *d) {
                                return None;
                            }
                            h.matching_local(&desc.sdp, (t.id == tab_id).then_some(req.peer))
                                .cloned()
                        })
                    } else {
                        None
                    };
                let grant = match &req.operation {
                    crate::browser::rtc_wire::Operation::BindTrack { capture, kind } => Some((
                        *capture,
                        *kind,
                        self.rtc_capture_granted(tab_id, version, document, *capture, *kind),
                    )),
                    _ => None,
                };
                let focused = self.current().is_some_and(|i| self.tabs[i].id == tab_id);
                let Some(tab) = self
                    .tabs
                    .iter_mut()
                    .find(|t| t.id == tab_id && live(t, version, document))
                else {
                    continue;
                };
                let (_, _, host) = tab.rtc_host.get_or_insert_with(|| {
                    (
                        version,
                        document,
                        crate::browser::rtc_document::Document::for_site(&origin),
                    )
                });
                let outcome = match grant {
                    Some((capture, kind, Some(capture_generation))) => host.bind_authorized_track(
                        req.peer,
                        req.id,
                        tab_id,
                        capture_generation,
                        document,
                        capture,
                        kind,
                    ),
                    Some((_, _, None)) => {
                        Err("The current page has no live permission for that track".into())
                    }
                    None => match &req.operation {
                        crate::browser::rtc_wire::Operation::Playout { enabled } => {
                            let gesture = !*enabled
                                || (focused
                                    && tab.rtc_activation.take().is_some_and(|(doc, when)| {
                                        doc == document && when.elapsed() < Duration::from_secs(1)
                                    }));
                            host.playout(
                                req.peer, req.id, tab_id, version, document, *enabled, gesture,
                            )
                            .and_then(|json| {
                                tab.commands
                                    .send(Command::RtcEvent {
                                        version,
                                        document,
                                        json,
                                    })
                                    .map_err(|_| "RTC renderer is gone".to_string())
                            })
                        }
                        _ => host.submit(&raw, allowed.as_ref()),
                    },
                };
                if let Err(reason) = outcome {
                    let json=serde_json::json!({"peer":req.peer,"id":req.id,"kind":if req.id==0{"fatal"}else{"error"},"value":reason}).to_string();
                    let _ = tab.commands.send(Command::RtcEvent {
                        version,
                        document,
                        json,
                    });
                }
            }
        }
        // CLOSE and navigation are privileged lifecycle events; no document token in a
        // page-authored request can preserve sockets over a tab/version change.
        let rtc_foreground = self.current();
        for (index, tab) in self.tabs.iter_mut().enumerate() {
            if tab.rtc_host.as_ref().is_some_and(|(_, d, _)| {
                *d != tab.permission_document || tab.discarded || tab.commands.is_closed()
            }) {
                tab.rtc_host = None;
            }
            if let Some((version, document, host)) = &mut tab.rtc_host
                && *version == tab.version
            {
                for _ in 0..8 {
                    let Some(json) = host.poll() else {
                        break;
                    };
                    if tab
                        .commands
                        .send(Command::RtcEvent {
                            version: *version,
                            document: *document,
                            json,
                        })
                        .is_err()
                    {
                        break;
                    }
                }
                for json in host.drain_received(rtc_foreground == Some(index), Instant::now()) {
                    let _ = tab.commands.send(Command::RtcEvent {
                        version: *version,
                        document: *document,
                        json,
                    });
                }
                #[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
                if let Some((peer, rgb)) = host.latest_video() {
                    let _ = tab.commands.send(Command::RtcVideoFrame {
                        version: *version,
                        document: *document,
                        peer,
                        rgb,
                        permit: None,
                    });
                }
                if host.is_idle() {
                    tab.rtc_host = None;
                }
            }
        }
        for origin in permission_refresh {
            self.refresh_site_permissions(&origin);
        }
        self.poll_site_permissions();
        for (target, request) in site_requests {
            self.run_site_permission(target, request, true);
        }
        if let Some(source) = page_source {
            self.show_text_dialog(crate::ui!(c"ページのソース", c"Page source"), &source);
        }
        for index in discard_tabs {
            self.discard_tab(index);
        }
        if discard_denied && let Some(index) = self.current() {
            self.tabs[index].status = crate::ui!(
                "入力中の内容や通信を保護するため、タブを休止できません。",
                "Cannot suspend this tab while it has pending input or active connections."
            )
            .into();
        }
        // A large URL batch can otherwise start hundreds of independent
        // network, parser and image pools before the first page is shown.
        if let Some(index) = self.tabs.iter().position(|t| t.queued_open)
            && self
                .tabs
                .iter()
                .filter(|t| t.engine_online && t.cancel.is_some() && t.page_height.is_none())
                .take(STARTUP_PARALLELISM)
                .count()
                < STARTUP_PARALLELISM
        {
            let address = self.tabs[index].committed.clone();
            self.restart_tab_engine(index, Action::Address(address, None));
        }
        if self.modules.tabs && self.discard_after_minutes != 0 && !self.downloads.active() {
            let idle = Duration::from_secs(u64::from(self.discard_after_minutes) * 60);
            for index in 0..self.tabs.len() {
                let tab = &self.tabs[index];
                if !tab.organization.pinned && tab.last_active.elapsed() >= idle {
                    self.request_discard(index, false);
                }
            }
        }
        if open_clear_data {
            self.show_clear_data();
        }
        if let Some(dialog) = &mut self.data_dialog {
            dialog.retain_tabs(
                &self
                    .tabs
                    .iter()
                    .map(|tab| (tab.id, tab.engine_online && !tab.commands.is_closed()))
                    .collect::<Vec<_>>(),
            );
        }
        tab_labels_changed |= !new_tabs.is_empty();
        for (index, tab) in new_tabs {
            use crate::browser::settings::SinglePageLinks;
            let Some(action) = self.link_action(tab.url, tab.source) else {
                continue;
            };
            if self.modules.tabs {
                self.add_tab(action, self.default_zoom, None, tab.foreground);
            } else if current == Some(index) && tab.foreground {
                match self.single_page_links {
                    SinglePageLinks::Current => self.navigate(action),
                    SinglePageLinks::Window if self.modules.windows => {
                        if let Some(window) = self.sibling_window() {
                            unsafe { show_window(&window.state) };
                            window.state.borrow_mut().add_tab(
                                action,
                                self.default_zoom,
                                None,
                                true,
                            );
                            WINDOWS.with(|windows| windows.borrow_mut().push(window));
                        }
                    }
                    SinglePageLinks::Window => unsafe {
                        gtk_label_set_text(
                            self.status,
                            crate::ui!(
                                c"追加ウィンドウがオフです。",
                                c"Additional windows are disabled."
                            )
                            .as_ptr(),
                        );
                    },
                    SinglePageLinks::Block => {}
                }
            }
        }
        if tab_labels_changed
            && let Some(search) = &mut self.tab_search
            && search.visible()
        {
            search.refresh(&self.tabs);
        }
        if self.modules.context
            && let Some((tab, menu)) = context
        {
            self.show_context_menu(tab, menu);
        }
        if self.modules.history && !visits.is_empty() {
            for page in visits {
                if let Err(error) = self.library.visit(&page) {
                    crate::ui_eprintln!(
                        "閲覧履歴に保存できません: {error}",
                        "Could not save history: {error}"
                    );
                }
            }
            self.library_refresh();
        }
        self.update_chrome();
        unsafe {
            let docked_width = if let Some(panel) = self.agent.get()
                && gtk_widget_get_parent(panel.root) == self.content
                && gtk_widget_get_visible(panel.root) != 0
            {
                gtk_widget_get_allocated_width(panel.root)
            } else {
                0
            };
            self.tab_bar
                .reserve_page_width(gtk_widget_get_allocated_width(self.content) - docked_width);
        }
        if let Some(index) = self.current() {
            let tab = &mut self.tabs[index];
            let live_resize = self.tab_bar.is_resizing();
            let now = Instant::now();
            if !live_resize || now >= self.next_drag_layout {
                tab.resize(tab.zoom);
                self.next_drag_layout = now + Duration::from_millis(70);
            }
            if tab.jump.is_some() {
                tab.apply_jump();
            }
            tab.request_paint(live_resize);
            if tab.paint_pending {
                self.start_frame_clock();
            }
        }
        if let Some(pair) = self.split
            && let Some(tab) = self
                .tabs
                .iter_mut()
                .find(|tab| pair.contains(tab.id) && tab.id != pair.focused)
        {
            tab.resize(tab.zoom);
            tab.apply_jump();
            tab.request_paint(false);
            if tab.paint_pending {
                self.start_frame_clock();
            }
        }
        if std::mem::take(&mut self.bookmarks_dirty) {
            self.library_refresh();
        }
        let active = self.current().map(|i| self.tabs[i].id);
        if let Some(i) = self.current() {
            let tab = &self.tabs[i];
            tab.input.flush(tab);
        }
        if self
            .agent
            .get()
            .is_some_and(|panel| panel.enabled_for_poll())
        {
            self.agent.poll(&mut self.tabs, active);
            self.poll_agent_browser();
        }
        if self.modules.downloads || self.downloads.active() {
            self.downloads
                .poll(self.window, &self.library, self.callbacks);
            if !self.modules.downloads && !self.downloads.active() {
                self.downloads.release();
            }
        }
        self.fit_downloads_button();
        self.fit_tab_titles();
        if self.show_tabs() {
            self.update_tab_preview();
        }
        if self.restore.is_some() && Instant::now() >= self.next_save {
            self.save_session();
            self.next_save = Instant::now() + Duration::from_secs(1);
        }
    }

    fn save_session(&mut self) {
        let Some(selected) = self.current() else {
            return;
        };
        let Some(store) = &mut self.restore else {
            return;
        };
        let tabs = self.tabs.iter().map(Tab::saved).collect();
        match store.save(restore::Snapshot { tabs, selected }) {
            Ok(true) => {}
            Ok(false) => self.restore = None,
            Err(error) => crate::ui_eprintln!(
                "タブの状態を保存できません: {error}",
                "Could not save tab state: {error}"
            ),
        }
    }

    fn update_address(&mut self) {
        let Some(index) = self.current() else { return };
        let tab = &self.tabs[index];
        let editing = unsafe { gtk_window_get_focus(self.window) } == self.address;
        let address = (tab.id, tab.address.clone(), editing, self.show_full_url);
        if self.shown_address.as_ref() == Some(&address) {
            return;
        }
        let display = if editing || self.show_full_url {
            address.1.clone()
        } else {
            compact_address(&address.1)
        };
        unsafe {
            gtk_entry_set_alignment(
                self.address,
                if !self.show_tabs() && !editing {
                    0.5
                } else {
                    0.0
                },
            );
            gtk_entry_set_text(self.address, ctext(&display).as_ptr());
            emphasize_address_domain(self.address, &display, editing);
            let tooltip = if address.1.is_empty() {
                ctext(crate::ui!(
                    "アドレスバーで検索 (Ctrl+L)",
                    "Search in address bar (Ctrl+L)"
                ))
            } else {
                ctext(&crate::ui_format!(
                    "アドレスバー (Ctrl+L)\n{}",
                    "Address bar (Ctrl+L)\n{}",
                    address.1
                ))
            };
            gtk_widget_set_tooltip_text(self.address, tooltip.as_ptr());
        }
        self.shown_address = Some(address);
    }

    fn focus_address(&mut self) {
        unsafe { gtk_widget_grab_focus(self.address) };
        self.update_address();
        unsafe { gtk_editable_select_region(self.address, 0, -1) };
    }

    fn cancel_address_edit(&mut self) -> bool {
        if unsafe { gtk_widget_has_focus(self.address) } == 0 {
            return false;
        }
        let Some(index) = self.current() else {
            return false;
        };
        let text = unsafe { read_c_string(gtk_entry_get_text(self.address)) };
        if text != self.tabs[index].address {
            self.shown_address = None;
            self.focus_address();
        } else if !self.loading {
            unsafe { gtk_widget_grab_focus(self.tabs[index].canvas) };
            self.update_address();
        } else {
            return false;
        }
        true
    }

    fn update_chrome(&mut self) {
        self.update_address();
        if self.modules.passwords {
            password_ui::update_button(self);
        }
        if is_private() {
            unsafe {
                gtk_widget_set_visible(self.password_button, 0);
            }
        }
        let Some(index) = self.current() else { return };
        self.sync_original_button(index);
        let tab = &self.tabs[index];
        self.library_widgets
            .set_bar_visible(self.modules.bookmarks && self.bookmarks_bar.visible(tab.home));
        let changed_tab = self.shown_tab != Some(tab.id);
        if changed_tab && self.show_tabs() {
            self.refresh_workspace(index);
        }
        if self.find_open && changed_tab {
            if let Some(previous) = self
                .shown_tab
                .and_then(|id| self.tabs.iter().find(|tab| tab.id == id))
            {
                let _ = previous
                    .commands
                    .send(Command::Find(String::new(), find::Direction::Current));
            }
            self.step_find(find::Direction::Current);
        }
        if let Some(widgets) = &mut self.find_widgets {
            widgets
                .update((self.find_open && tab.find.query == self.find_query).then_some(&tab.find));
        }
        let page = self.current_library_page();
        if self.modules.bookmarks {
            self.library_widgets.update_star(page.as_ref());
        }
        unsafe {
            if self.shown_connection != (tab.connection_security, tab.home) {
                let (icon, description, _) = connection_indicator(tab.connection_security);
                let tooltip = ctext(&crate::ui_format!(
                    "サイト情報 · {}",
                    "Site information · {}",
                    description.to_string_lossy()
                ));
                if tab.home {
                    Icon::Search.set_button(
                        self.connection_button,
                        crate::ui!(
                            c"アドレスバーで検索 (Ctrl+L)",
                            c"Search in address bar (Ctrl+L)"
                        ),
                    );
                } else {
                    icon.set_button(self.connection_button, &tooltip);
                }
                self.shown_connection = (tab.connection_security, tab.home);
            }
            gtk_window_set_title(
                self.window,
                ctext(&format!(
                    "{} — {}Hayate",
                    tab.title,
                    if is_private() {
                        crate::ui!("プライベート · ", "Private · ")
                    } else {
                        ""
                    }
                ))
                .as_ptr(),
            );
            let status = if tab.slow_script != 0 {
                crate::ui!(
                    "スクリプトの実行に時間がかかっています。Esc で停止できます。",
                    "Script running slowly. Press Esc to stop."
                )
            } else if tab.loading {
                &tab.status
            } else {
                tab.hovered_link.as_deref().unwrap_or(&tab.status)
            };
            gtk_label_set_text(self.status, ctext(status).as_ptr());
            gtk_widget_set_visible(self.status, (!status.is_empty()).into());
            gtk_widget_set_sensitive(self.back, (tab.back || tab.pending_destination).into());
            gtk_widget_set_sensitive(self.forward, tab.forward.into());
            if self.shown_tab != Some(tab.id) {
                for item in &self.tabs {
                    let Some(ui) = &item.ui else { continue };
                    let context = gtk_widget_get_style_context(ui.header);
                    if item.id == tab.id {
                        gtk_style_context_add_class(context, c"active".as_ptr());
                    } else {
                        gtk_style_context_remove_class(context, c"active".as_ptr());
                    }
                }
                self.shown_tab = Some(tab.id);
            }
            if !self.menu_widgets.zoom_reset.is_null() && self.shown_zoom != tab.zoom {
                gtk_button_set_label(
                    self.menu_widgets.zoom_reset,
                    ctext(&format!("{}%", tab.zoom)).as_ptr(),
                );
                self.shown_zoom = tab.zoom;
            }
            let loading = tab.loading;
            if loading != self.loading {
                let (icon, tooltip) = if loading {
                    (
                        Icon::Close,
                        crate::ui!(c"読み込みを停止 (Esc)", c"Stop loading (Esc)"),
                    )
                } else {
                    (
                        Icon::Refresh,
                        crate::ui!(
                            c"再読み込み (Ctrl+R / F5、キャッシュを消去: Ctrl+Shift+R / Ctrl+F5)",
                            c"Reload (Ctrl+R / F5), bypass cache (Ctrl+Shift+R / Ctrl+F5)"
                        ),
                    )
                };
                icon.set_button(self.reload, tooltip);
                if !loading {
                    gtk_entry_set_progress_fraction(self.address, 0.0);
                }
                self.loading = loading;
            }
            if loading {
                gtk_entry_progress_pulse(self.address);
            }
        }
    }

    fn current_site_data_url(&self) -> Option<url::Url> {
        let tab = &self.tabs[self.current()?];
        let mut url = url::Url::parse(&tab.committed).ok()?;
        if tab.pending_destination || !matches!(url.scheme(), "http" | "https") {
            return None;
        }
        url.set_path("/");
        url.set_query(None);
        url.set_fragment(None);
        url.set_username("").ok()?;
        url.set_password(None).ok()?;
        Some(url)
    }

    fn show_site_panel(&mut self) {
        self.site_data_target = self.current_site_data_url();
        unsafe {
            gtk_widget_set_sensitive(
                self.site_data_button,
                self.site_data_target.is_some().into(),
            );
        }
        let Some(index) = self.current() else {
            return;
        };
        let (_, detail, certificate) = connection_indicator(self.tabs[index].connection_security);
        let host = url::Url::parse(&self.tabs[index].address)
            .ok()
            .and_then(|url| {
                let host = url.host_str()?;
                Some(
                    url.port()
                        .map_or_else(|| host.to_owned(), |port| format!("{host}:{port}")),
                )
            })
            .unwrap_or_else(|| self.tabs[index].address.clone());
        self.site_permissions
            .show(site_ui::Target::for_tab(&self.tabs[index]));
        unsafe {
            gtk_label_set_text(self.site_title, ctext(&host).as_ptr());
            gtk_label_set_text(self.site_detail, detail.as_ptr());
            gtk_label_set_text(self.site_cert, certificate.as_ptr());
            gtk_popover_popup(self.site_popover);
        }
    }

    fn page_source(&mut self, save: bool) {
        if (save && !self.modules.save_page) || (!save && !self.modules.source) {
            return;
        }
        if let Some(tab) = self.current().and_then(|index| self.tabs.get(index)) {
            let _ = tab.commands.send(Command::PageSource {
                version: tab.version,
                save,
            });
        }
    }

    fn print_page(&mut self) {
        if !(self.modules.print) {
            return;
        }
        if let Some(tab) = self.current().and_then(|index| self.tabs.get(index)) {
            let _ = tab.commands.send(Command::PrintPage(tab.version));
        }
    }

    fn open_developer_console(&mut self) {
        if !(self.modules.console) {
            return;
        }
        self.dismiss_popovers();
        if let Some(tab) = self.current().and_then(|index| self.tabs.get_mut(index))
            && let Some(engine) = &tab.engine
        {
            tab.console
                .get_or_insert_with(|| console::Panel::new(self.window, engine.console.clone()))
                .show(self.window);
        }
    }

    fn show_text_dialog(&self, title: &CStr, source: &str) {
        unsafe {
            let shell = modal::Dialog::new(self.window, title);
            let dialog = shell.widget;
            gtk_window_set_modal(dialog, 0);
            gtk_window_set_default_size(
                dialog,
                crate::desktop::dpi::px(900),
                crate::desktop::dpi::px(640),
            );
            shell.button(crate::ui!(c"閉じる", c"Close"), -6);
            let scroll = gtk_scrolled_window_new(ptr::null_mut(), ptr::null_mut());
            let view = gtk_text_view_new();
            gtk_text_view_set_editable(view, 0);
            gtk_text_view_set_monospace(view, 1);
            gtk_text_buffer_set_text(gtk_text_view_get_buffer(view), ctext(source).as_ptr(), -1);
            gtk_container_add(scroll, view);
            gtk_box_pack_start(shell.content, scroll, 1, 1, 0);
            shell.on_response(close_text_dialog, ptr::null_mut());
            gtk_widget_show_all(dialog);
        }
    }

    fn dismiss_outside_panels(&mut self, target: *mut Widget) {
        for panel in [
            self.library_widgets.popover,
            self.extension_widgets.popover,
            self.downloads.panel,
            self.menu_widgets.popover,
            self.tab_search
                .as_ref()
                .map_or(ptr::null_mut(), |search| search.popover),
            self.site_popover,
        ] {
            unsafe {
                if panel.is_null() || gtk_widget_get_visible(panel) == 0 {
                    continue;
                }
                let anchor = gtk_popover_get_relative_to(panel);
                let contains = |widget: *mut Widget| {
                    !target.is_null()
                        && !widget.is_null()
                        && (target == widget || gtk_widget_is_ancestor(target, widget) != 0)
                };
                if !contains(panel) && !contains(anchor) {
                    gtk_popover_popdown(panel);
                }
            }
        }
    }

    fn dismiss_popovers(&mut self) {
        self.hide_tab_preview();
        unsafe {
            self.library_widgets.popdown();
            self.extension_widgets.popdown();
            self.downloads.popdown();
            self.menu_widgets.popdown();
            if let Some(search) = &self.tab_search {
                search.popdown();
            }
            gtk_popover_popdown(self.site_popover);
        }
        self.dismiss_context_menus();
    }

    fn dismiss_context_menus(&mut self) {
        unsafe {
            if let Some(popup) = self.context_popup.take() {
                gtk_widget_destroy(popup.widget);
            }
            if let Some(popup) = self.workspace_popup.take() {
                gtk_widget_destroy(popup.widget);
            }
            if let Some(popup) = self.tab_popup.take() {
                gtk_widget_destroy(popup.widget);
            }
        }
    }

    fn sync_settings(&mut self) {
        let stamp = settings_stamp(self.settings_path.as_deref());
        if stamp == self.settings_stamp {
            return;
        }
        self.settings_stamp = stamp;
        let mut settings = Settings::load();
        if self.english_ui != crate::ui::english() {
            self.english_ui = crate::ui::english();
            self.menu_widgets.invalidate();
            self.library_widgets.relabel();
            self.tab_bar.relabel();
            self.shown_address = None;
            if let Some(index) = self.current() {
                self.loading = !self.tabs[index].loading;
                self.shown_connection.1 = !self.tabs[index].home;
            }
            unsafe {
                icon::relabel(self.back, icon::tip_back());
                icon::relabel(self.forward, icon::tip_forward());
                icon::relabel(self.home_button, icon::tip_home());
                icon::relabel(self.password_button, icon::tip_lock());
                icon::relabel(self.settings_button, icon::tip_settings());
                icon::relabel(self.menu_widgets.button, icon::tip_more());
                icon::relabel(self.downloads.button, icon::tip_download());
                icon::relabel(self.extension_widgets.button, icon::tip_extension());
                if let Some(panel) = self.agent.get() {
                    icon::relabel(panel.button, icon::tip_agent());
                }
            }
        }
        self.choose_single_page(&mut settings);
        if self.modules.extensions != settings.modules.extensions {
            self.spare_engine.take();
            self.next_spare = self.prewarm_tabs.then(Instant::now);
        }
        for tab in &self.tabs {
            let _ = tab.commands.send(Command::SettingsChanged);
        }
        if self.modules.diagnostics != settings.modules.diagnostics {
            for tab in &self.tabs {
                let _ = tab.commands.send(Command::Diagnostics(
                    settings.modules.diagnostics && !is_private(),
                ));
            }
        }
        if self.modules.preload != settings.modules.preload {
            for tab in &self.tabs {
                let _ = tab
                    .commands
                    .send(Command::Preload(settings.modules.preload && !is_private()));
            }
        }
        if self.modules.bookmarks != settings.modules.bookmarks
            || self.modules.history_list != settings.modules.history_list
        {
            self.library_widgets.close_if_open();
            self.close_library_manager();
        }
        self.modules = settings.modules;
        crate::diagnostics::set_module_enabled(self.modules.diagnostics);
        self.single_page_links = settings.single_page_links;
        settings.prewarm_tabs &= self.modules.tabs;
        for tab in &mut self.tabs {
            tab.passwords_enabled = self.modules.passwords;
        }
        self.library_widgets
            .set_search_engine(settings.search_engine);
        self.horizontal_tab_width = settings.horizontal_tab_width;
        self.vertical_tab_width = settings.vertical_tab_width;
        self.tab_bar.set_column_width(settings.vertical_tab_width);
        if settings.tab_bar_position != self.tab_bar.position() {
            if let Some(search) = &self.tab_search {
                search.popdown();
            }
            self.dismiss_context_menus();
            self.tab_bar.set_position(settings.tab_bar_position);
        }
        self.sync_sidebar(&settings);
        self.show_full_url = settings.show_full_url;
        self.default_zoom = settings.zoom;
        self.tab_limit = usize::from(settings.tab_limit);
        if self.prewarm_tabs != settings.prewarm_tabs {
            self.prewarm_tabs = settings.prewarm_tabs;
            self.next_spare = self.prewarm_tabs.then(Instant::now);
            if !self.prewarm_tabs {
                self.spare_engine.take();
            }
        }
        self.discard_after_minutes = settings.discard_after_minutes;
        self.bookmarks_bar = settings.bookmarks_bar;
        self.library_widgets
            .set_bar_appearance(settings.bookmark_bar_compact, settings.bookmark_label_width);
        self.sync_modules();
        self.library_refresh();
        if settings.theme != self.theme
            || settings.appearance_style != self.appearance_style
            || settings.ui_font != self.ui_font
        {
            self.ui_font = settings.ui_font.clone();
            self.theme = settings.theme;
            self.appearance_style = settings.appearance_style;
            unsafe { load_chrome_style(self.style_provider, &settings) };
        }
    }

    fn mouse_history(&mut self, event: *const GdkEvent) -> c_int {
        if !self.modules.gestures || !self.modules.navigation {
            return 0;
        }
        let mut button = 0;
        if unsafe { gdk_event_get_button(event, &mut button) } == 0 {
            return 0;
        }
        let action = match button {
            8 => Action::Back,
            9 => Action::Forward,
            // GDK Win32 reports the two XBUTTON messages as press buttons 4 and 5.
            4 if cfg!(windows) => Action::Back,
            5 if cfg!(windows) => Action::Forward,
            _ => return 0,
        };
        self.navigate(action);
        1
    }

    fn mouse(&mut self, canvas: *mut Widget, x: f64, y: f64, input: PointerClick) {
        self.dismiss_context_menus();
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.canvas == canvas) else {
            return;
        };
        if tab.page_height.is_none() || tab.rendered_zoom != tab.zoom || !tab.tile_matches_scroll()
        {
            return;
        }
        let scroll = tab.scroll();
        let (version, cancel) = tab.begin();
        if let Some(engine) = &tab.engine {
            engine
                .console
                .push(&format!("[UI] click sent version={version}"));
        }
        if input.middle && self.modules.autoscroll {
            tab.autoscroll = Some(autoscroll::Autoscroll::new((x, y)));
        } else if !(input.control || input.shift || input.alt || input.meta) {
            tab.rtc_activation = Some((tab.permission_document, Instant::now()));
        }
        if tab
            .commands
            .send(Command::Click {
                document: tab.permission_document,
                x: (x + tab.left_pixels()) / tab.scale(),
                y: y / tab.scale() + scroll,
                input,
                version,
                scroll,
                cancel,
            })
            .is_err()
        {
            tab.cancel();
        }
    }

    fn hover(&mut self, canvas: *mut Widget, point: Option<(f64, f64)>) {
        let Some(tab) = self.tabs.iter().find(|tab| tab.canvas == canvas) else {
            return;
        };
        let point = point
            .filter(|_| tab.rendered_zoom == tab.zoom)
            .map(|(x, y)| tab.document_point(x, y));
        let _ = tab.commands.send(Command::Hover(point));
    }

    fn editor_activate(&mut self, widget: *mut Widget, key: EnterKey) -> bool {
        let Some(tab) = self.tabs.iter_mut().find(|tab| {
            tab.editor
                .as_ref()
                .is_some_and(|editor| editor.widget == widget)
        }) else {
            return false;
        };
        let id = tab.editor.as_ref().unwrap().id;
        let scroll = tab.scroll();
        let (version, cancel) = tab.begin();
        if tab
            .commands
            .send(Command::Commit {
                id,
                key,
                document: tab.permission_document,
                version,
                scroll,
                cancel,
            })
            .is_err()
        {
            tab.cancel();
            return false;
        }
        true
    }
}

unsafe fn read_c_string(ptr: *const std::ffi::c_char) -> String {
    if ptr.is_null() {
        String::new()
    } else {
        unsafe { CStr::from_ptr(ptr) }
            .to_string_lossy()
            .into_owned()
    }
}

fn close_visible_panel(panel: *mut Widget) -> bool {
    unsafe {
        if panel.is_null() || gtk_widget_get_visible(panel) == 0 {
            return false;
        }
        gtk_widget_set_visible(panel, 0);
        true
    }
}

fn text_buffer_text(buffer: *mut Widget) -> String {
    unsafe {
        let mut value = ptr::null_mut::<std::ffi::c_char>();
        g_object_get(
            buffer,
            c"text".as_ptr(),
            &mut value,
            ptr::null::<std::ffi::c_char>(),
        );
        let text = read_c_string(value);
        g_free(value.cast());
        text
    }
}

fn ctext(text: &str) -> CString {
    CString::new(text.replace('\0', "\u{fffd}")).expect("NULs removed")
}

unsafe fn connect(widget: *mut Widget, signal: &CStr, handler: *const c_void, data: *mut c_void) {
    // The caller supplies a C callback with the signature of this specific GTK signal.
    unsafe {
        g_signal_connect_data(widget, signal.as_ptr(), handler, data, None, 0);
    }
}

fn callback(data: *mut c_void, action: impl FnOnce(&mut State) -> c_int) -> c_int {
    match catch_unwind(AssertUnwindSafe(|| {
        if let Some(cell) = CallbackTarget::state(data)
            && let Ok(mut state) = cell.try_borrow_mut()
            && state.alive
        {
            return action(&mut state);
        }
        0
    })) {
        Ok(result) => result,
        Err(_) => {
            crate::ui_eprintln!(
                "GTK のコールバックを続行できませんでした。",
                "Could not continue GTK callback."
            );
            unsafe {
                gtk_main_quit();
            }
            0
        }
    }
}

unsafe fn set_rgba_image(image: *mut Widget, rgba: &[u8], width: c_int, height: c_int) -> bool {
    unsafe {
        let bytes = g_bytes_new(rgba.as_ptr(), rgba.len());
        let pixbuf = gdk_pixbuf_new_from_bytes(bytes, 0, 1, 8, width, height, width * 4);
        g_bytes_unref(bytes);
        if pixbuf.is_null() {
            return false;
        }
        gtk_image_set_from_pixbuf(image, pixbuf);
        g_object_unref(pixbuf);
        true
    }
}

extern "C" fn show_site_panel(_: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        if state.current().is_some_and(|i| state.tabs[i].home) {
            state.focus_address();
        } else {
            state.show_site_panel();
        }
        0
    });
}

extern "C" fn show_site_data(_: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        if let Some(url) = state.current_site_data_url()
            && state.site_data_target.as_ref() == Some(&url)
        {
            unsafe { gtk_popover_popdown(state.site_popover) };
            state.show_data_dialog(Some(url));
        }
        0
    });
}

extern "C" fn delete_event(
    _window: *mut Widget,
    _event: *const GdkEvent,
    data: *mut c_void,
) -> c_int {
    callback(data, |state| {
        if !state.may_close_window() {
            return 1;
        }
        state.save_session();
        0
    })
}

extern "C" fn dismiss(_widget: *mut Widget, data: *mut c_void) -> c_int {
    callback(data, |state| {
        state.dismiss_context_menus();
        0
    })
}

extern "C" fn capture_press(
    gesture: *mut Widget,
    _count: c_int,
    _x: f64,
    _y: f64,
    data: *mut c_void,
) {
    let target = unsafe {
        let event =
            gtk_gesture_get_last_event(gesture, gtk_gesture_single_get_current_sequence(gesture));
        if event.is_null() {
            return;
        }
        gtk_get_event_widget(event)
    };
    callback(data, |state| {
        if let Some(index) = state.current() {
            let tab = &mut state.tabs[index];
            if target != tab.canvas {
                tab.stop_autoscroll();
            }
        }
        state.dismiss_outside_panels(target);
        0
    });
}

unsafe fn emphasize_address_domain(entry: *mut Widget, display: &str, editing: bool) {
    let url = url::Url::parse(display).ok().filter(|url| {
        !editing && matches!(url.scheme(), "http" | "https") && url.as_str() == display
    });
    unsafe {
        if let Some(url) = url {
            let attrs = pango_attr_list_new();
            let domain = pango_attr_weight_new(700);
            (*domain).start_index = url[..url::Position::BeforeHost].len() as c_uint;
            (*domain).end_index = url[..url::Position::AfterHost].len() as c_uint;
            pango_attr_list_insert(attrs, domain);
            gtk_entry_set_attributes(entry, attrs);
            pango_attr_list_unref(attrs);
        } else {
            gtk_entry_set_attributes(entry, ptr::null_mut());
        }
    }
}

fn compact_address(value: &str) -> String {
    url::Url::parse(value)
        .ok()
        .filter(|url| matches!(url.scheme(), "http" | "https"))
        .and_then(|url| {
            let host = url.host_str()?;
            Some(
                url.port()
                    .map_or_else(|| host.to_owned(), |port| format!("{host}:{port}")),
            )
        })
        .unwrap_or_else(|| value.to_owned())
}

extern "C" fn address_press(
    entry: *mut Widget,
    event: *const GdkEvent,
    data: *mut c_void,
) -> c_int {
    let (mut button, mut modifiers) = (0, 0);
    unsafe {
        if gdk_event_get_button(event, &mut button) == 0 || button != 1 {
            return 0;
        }
        gdk_event_get_state(event, &mut modifiers);
    }
    if modifiers & (SHIFT_MASK | CONTROL_MASK | MOD1_MASK | META_MASK) != 0 {
        return 0;
    }
    callback(data, |state| {
        if unsafe { gtk_window_get_focus(state.window) } == entry {
            return 0;
        }
        state.focus_address();
        1
    })
}

extern "C" fn window_press(
    _window: *mut Widget,
    event: *const GdkEvent,
    data: *mut c_void,
) -> c_int {
    callback(data, |state| {
        state.dismiss_context_menus();
        state.mouse_history(event)
    })
}

extern "C" fn window_resized(window: *mut Widget, _allocation: *const c_void, data: *mut c_void) {
    callback(data, |state| {
        unsafe {
            let width = dpi::logical(gtk_widget_get_allocated_width(window));
            let compact = !state.modules.extensions
                || (state.modules.menu && width < if state.show_tabs() { 620 } else { 900 });
            let extensions = &state.extension_widgets;
            if !extensions.button.is_null()
                && (gtk_widget_get_visible(extensions.button) != 0) == compact
            {
                extensions.popdown();
                gtk_widget_set_visible(extensions.button, (!compact).into());
                gtk_popover_set_relative_to(
                    extensions.popover,
                    if compact {
                        state.menu_widgets.button
                    } else {
                        extensions.button
                    },
                );
            }

            let Some(panel) = state.agent.get() else {
                return 0;
            };
            let sidebar = panel.root;
            let overlay = width < 850
                || width
                    < 252
                        + state.tab_bar.vertical_width()
                        + i32::from(state.agent.preferred_width());
            if (gtk_widget_get_parent(sidebar) == state.page_overlay) != overlay {
                let reference = g_object_ref(sidebar.cast());
                gtk_container_remove(gtk_widget_get_parent(sidebar), sidebar);
                if overlay {
                    gtk_widget_set_halign(sidebar, ALIGN_END);
                    gtk_overlay_add_overlay(state.page_overlay, sidebar);
                } else {
                    gtk_widget_set_halign(sidebar, 0);
                    gtk_box_pack_start(state.content, sidebar, 0, 0, 0);
                    if state.tab_bar.position() == crate::browser::settings::TabBarPosition::Right {
                        gtk_box_reorder_child(state.content, sidebar, 1);
                    }
                }
                g_object_unref(reference);
            }
        }
        0
    });
}

extern "C" fn destroy(_window: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        if state.agent.get().is_some() {
            state.agent.flush_model();
        }
        state.alive = false;
        state.site_permissions.close();
        state.downloads.shutdown(&state.library);
        for tab in &mut state.tabs {
            tab.cancel();
        }
        0
    });
    unsafe { g_idle_add(reap_windows, ptr::null_mut()) };
}

extern "C" fn reap_windows(_: *mut c_void) -> c_int {
    WINDOWS.with(|windows| {
        let mut windows = windows.borrow_mut();
        windows.retain(|window| window.state.try_borrow().map_or(true, |state| state.alive));
        if windows.is_empty() {
            unsafe { gtk_main_quit() };
        }
    });
    0
}

// Modal dialogs run a nested GTK loop while their caller holds State.
// Skip a busy tick without returning G_SOURCE_REMOVE to GLib.
fn timer_callback(data: *mut c_void, tick: impl FnOnce(&mut State)) -> c_int {
    if CallbackTarget::state(data).is_some_and(|state| state.try_borrow_mut().is_err()) {
        return 1;
    }
    callback(data, |state| {
        tick(state);
        1
    })
}

// Keep the ordinary timer for background work and unmapped windows.
// A tick only drains new frames while the page is actively painting.
extern "C" fn frame_tick(_: *mut Widget, clock: *mut c_void, data: *mut c_void) -> c_int {
    if CallbackTarget::state(data).is_some_and(|state| state.try_borrow_mut().is_err()) {
        return 1;
    }
    callback(data, |state| {
        let mut interval = 0;
        unsafe {
            gdk_frame_clock_get_refresh_info(
                clock,
                g_get_monotonic_time(),
                &mut interval,
                ptr::null_mut(),
            );
        }
        if (1_000..=100_000).contains(&interval) {
            state.frame_period = interval as u64;
        }
        let current = state.current();
        if current.is_some_and(|i| state.tabs[i].commands.take_frame_ready()) {
            state.last_frame_poll = Some(Instant::now());
            state.poll();
        } else if !current.is_some_and(|i| state.tabs[i].paint_pending)
            && state
                .last_frame_poll
                .is_none_or(|last| last.elapsed() >= POLL_INTERVAL)
        {
            state.last_frame_poll = None;
            return 0;
        }
        1
    })
}

const POLL_INTERVAL: Duration = Duration::from_millis(35);

extern "C" fn timer(data: *mut c_void) -> c_int {
    // Two drains between consecutive GTK ticks can replace a completed
    // animation frame before GTK ever gets a chance to draw it.
    timer_callback(data, |state| {
        if state
            .last_frame_poll
            .is_none_or(|last| last.elapsed() >= POLL_INTERVAL)
        {
            state.poll();
        }
    })
}

extern "C" fn rtc_playout_timer(data: *mut c_void) -> c_int {
    timer_callback(data, |state| {
        let focused = state.current();
        let now = Instant::now();
        for (index, tab) in state.tabs.iter_mut().enumerate() {
            if let Some((_, _, rtc)) = tab.rtc_host.as_mut() {
                rtc.tick_playout(focused == Some(index), now);
            }
        }
    })
}

extern "C" fn draw(canvas: *mut Widget, cairo: *mut c_void, data: *mut c_void) -> c_int {
    callback(data, |state| {
        if let Some(tab) = state.tabs.iter_mut().find(|tab| tab.canvas == canvas) {
            let scale = tab.scale();
            let widget = tab.widget_rect();
            let scroll = tab.scroll_pixels();
            let left = tab.tile_left;
            unsafe { crate::raster::draw_canvas_background(cairo, widget, tab.page_background) };
            let layout_fits = tab.layout_fits();
            let agent_cursor = state.agent.get().and_then(|panel| panel.cursor(tab));
            if tab.tile.is_some() {
                tab.trace_paint("draw", tab.displayed_paint_sequence);
            }
            if let Some(tile) = &mut tab.tile {
                if tab.tile_zoom != tab.zoom {
                    let ratio = f64::from(tab.zoom) / f64::from(tab.tile_zoom);
                    unsafe { tile.draw_scaled(cairo, widget, scroll, ratio) };
                    return 0;
                }
                if tile.overlap(widget, scroll) <= 0.0 {
                    // Keep the previous region visible until the paint worker
                    // returns pixels at the new offset.
                    let previous = if scroll < tile.top {
                        tile.top
                    } else {
                        (tile.top + f64::from(tile.height) - widget.height).max(tile.top)
                    };
                    unsafe { tile.draw(cairo, widget, previous) };
                    return 0;
                }
                unsafe {
                    tile.draw(cairo, widget, scroll);
                    crate::raster::draw_selection(
                        cairo,
                        &tab.selection.rects,
                        scale,
                        [left, scroll],
                        widget,
                    );
                    if state.find_open && state.find_query == tab.find.query {
                        crate::raster::draw_highlights(
                            cairo,
                            &tab.find.hits,
                            tab.find.selected,
                            scale,
                            [left, scroll],
                            widget,
                        );
                    }
                }
                if layout_fits && let Some((x, y)) = agent_cursor {
                    unsafe {
                        crate::raster::draw_agent_cursor(
                            cairo,
                            x * scale - left,
                            y * scale - scroll,
                        )
                    };
                }
                if tab.engine_online
                    && layout_fits
                    && tab.address == "hayate:licenses"
                    && tab.displayed_paint_sequence >= tab.first_paint_sequence
                    && tile.overlap(widget, scroll) > 0.0
                    && unsafe { gtk_widget_get_mapped(canvas) } != 0
                    && let Some(path) = state.package_smoke_report.take()
                    && let Err(error) = std::fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(path)
                        .and_then(|mut report| {
                            std::io::Write::write_all(&mut report, b"hayate:licenses\n")
                        })
                {
                    eprintln!("Could not write package smoke report: {error}");
                }
            }
        }
        0
    })
}

extern "C" fn adjustment_changed(adjustment: *mut Adjustment, data: *mut c_void) {
    callback(data, |state| {
        if let Some(tab) = state
            .tabs
            .iter_mut()
            .find(|tab| tab.adjustment == adjustment || tab.horizontal_adjustment == adjustment)
        {
            tab.scroll_changed();
            tab.report_viewport_offset();
            tab.request_paint(state.tab_bar.is_resizing());
            if tab.paint_pending {
                state.start_frame_clock();
            }
        }
        0
    });
}

extern "C" fn viewport_scroll(
    surface: *mut Widget,
    event: *const GdkEvent,
    data: *mut c_void,
) -> c_int {
    callback(data, |state| {
        let Some(tab) = state.tabs.iter_mut().find(|tab| {
            tab.surface == surface || tab.scrollbar == surface || tab.horizontal_bar == surface
        }) else {
            return 0;
        };
        tab.trace_paint("input", tab.displayed_paint_sequence);
        let (mut dx, mut dy, mut direction, mut modifiers) = (0.0, 0.0, 0, 0);
        unsafe {
            gdk_event_get_state(event, &mut modifiers);
            if modifiers & CONTROL_MASK != 0 {
                return 0;
            }
            if gdk_event_get_scroll_deltas(event, &mut dx, &mut dy) == 0 {
                if gdk_event_get_scroll_direction(event, &mut direction) == 0 {
                    return 0;
                }
                dy = match direction {
                    0 => -1.0,
                    1 => 1.0,
                    _ => 0.0,
                };
                dx = match direction {
                    2 => -1.0,
                    3 => 1.0,
                    _ => 0.0,
                };
            }
        }
        if !dx.is_finite() || !dy.is_finite() || dx == 0.0 && dy == 0.0 {
            return 0;
        }
        if (modifiers & SHIFT_MASK != 0 || surface == tab.horizontal_bar) && dx == 0.0 {
            dx = dy;
            dy = 0.0;
        }
        let mut point = (0.0, 0.0);
        if unsafe { gdk_event_get_coords(event, &mut point.0, &mut point.1) } == 0 {
            point = (-1.0, -1.0);
        }
        // A new tab has no scroll range until the first layout arrives. Keep
        // input for that navigation only. An existing page scrolls immediately.
        if tab.page_height.is_none() && tab.cancel.is_some() && dy != 0.0 {
            tab.initial_scroll_delta += dy * 48.0;
            return 1;
        }
        let before = [tab.left_pixels(), tab.scroll_pixels()];
        let handled = if surface == tab.scrollbar || surface == tab.horizontal_bar {
            // Coordinates here are relative to the bar, not the page.
            tab.scroll_by([dx * 48., dy * 48.])
        } else {
            tab.scroll_at(point, [dx * 48.0, dy * 48.0])
        };
        if [tab.left_pixels(), tab.scroll_pixels()] != before {
            tab.request_paint(state.tab_bar.is_resizing());
            if tab.paint_pending {
                state.start_frame_clock();
            }
        }
        handled.into()
    })
}

extern "C" fn button_press(
    canvas: *mut Widget,
    event: *const GdkEvent,
    data: *mut c_void,
) -> c_int {
    callback(data, |state| {
        if let Some(pair) = &mut state.split
            && let Some(tab) = state.tabs.iter().find(|tab| tab.canvas == canvas)
            && pair.contains(tab.id)
            && pair.focused != tab.id
        {
            pair.focused = tab.id;
            state.update_chrome();
        }
        if engine::tracing()
            && let Some(i) = state.current()
        {
            let tab = &state.tabs[i];
            tab.trace_paint("input", tab.displayed_paint_sequence);
        }
        let (mut button, mut x, mut y) = (0, 0.0, 0.0);
        if unsafe {
            gdk_event_get_button(event, &mut button) == 0
                || gdk_event_get_coords(event, &mut x, &mut y) == 0
        } {
            return 0;
        }
        if !matches!(button, 1..=3) {
            return state.mouse_history(event);
        }
        state.dismiss_context_menus();
        let mut modifiers = 0;
        unsafe {
            gdk_event_get_state(event, &mut modifiers);
            gtk_widget_grab_focus(canvas);
        }
        let input = PointerClick {
            middle: button == 2,
            control: modifiers & CONTROL_MASK != 0,
            shift: modifiers & SHIFT_MASK != 0,
            alt: modifiers & MOD1_MASK != 0,
            meta: modifiers & META_MASK != 0,
            viewport_point: None,
        };
        if let Some(tab) = state.tabs.iter_mut().find(|tab| tab.canvas == canvas)
            && tab.stop_autoscroll()
        {
            return 1;
        }
        if button == 2 {
            state.mouse(canvas, x, y, input);
            return 1;
        }
        let Some(tab) = state.tabs.iter_mut().find(|tab| tab.canvas == canvas) else {
            return 0;
        };
        if !tab.tile_matches_scroll() {
            return 1;
        }
        let mut clicks = 1;
        unsafe { gdk_event_get_click_count(event, &mut clicks) };
        if button == 1 && clicks > 1 && tab.page_height.is_some() && tab.rendered_zoom == tab.zoom {
            let point = tab.document_point(x, y);
            tab.press = Some(PrimaryPress {
                point: (x, y),
                document_point: point,
                input,
                dragged: false,
                multiple: true,
                uri: None,
            });
            let unit = if clicks >= 3 {
                find::SelectionUnit::Paragraph
            } else {
                find::SelectionUnit::Word
            };
            let _ = tab.commands.send(Command::SelectText {
                point,
                unit,
                version: tab.version,
            });
            return 1;
        }
        if (tab.cancel.is_some() && button != 1)
            || tab.page_height.is_none()
            || tab.rendered_zoom != tab.zoom
        {
            return 1;
        }
        let point = tab.document_point(x, y);
        let version = tab.version;
        if button == 3 {
            let _ = tab.commands.send(Command::ContextMenu {
                point,
                version,
                widget_point: (x as i32, y as i32),
            });
        } else {
            tab.selection = find::TextSelection::default();
            unsafe { gtk_widget_queue_draw(canvas) };
            tab.press = Some(PrimaryPress {
                point: (x, y),
                document_point: point,
                input,
                dragged: false,
                multiple: false,
                uri: None,
            });
            if !tab.loading {
                let _ = tab
                    .commands
                    .send(Command::BeginSelection { point, version });
            }
        }
        1
    })
}

extern "C" fn motion_notify(
    canvas: *mut Widget,
    event: *const GdkEvent,
    data: *mut c_void,
) -> c_int {
    callback(data, |state| {
        let (mut x, mut y) = (0.0, 0.0);
        if unsafe { gdk_event_get_coords(event, &mut x, &mut y) } == 0 {
            return 0;
        }
        if let Some(scroll) = state
            .tabs
            .iter_mut()
            .find(|tab| tab.canvas == canvas)
            .and_then(|tab| tab.autoscroll.as_mut())
        {
            scroll.point_at(Some((x, y)));
            return 0;
        }
        if let Some(tab) = state.tabs.iter_mut().find(|tab| tab.canvas == canvas)
            && let Some(press) = &mut tab.press
        {
            press.dragged |= (press.point.0 - x).abs().max((press.point.1 - y).abs()) >= 4.0;
            if press.dragged {
                if !press.input.alt
                    && !press.input.shift
                    && let Some(uri) = press.uri.take()
                {
                    tab.drag_uri = Some(uri);
                    if drag_ui::start_page_drag(canvas, event, press.point) {
                        tab.press = None;
                        return 1;
                    }
                    tab.drag_uri = None;
                }
                let point = tab.document_point(x, y);
                let _ = tab.commands.send(Command::ExtendSelection {
                    released: false,
                    point,
                    version: tab.version,
                });
            }
        }
        state.hover(canvas, Some((x, y)));
        0
    })
}

extern "C" fn button_release(
    canvas: *mut Widget,
    event: *const GdkEvent,
    data: *mut c_void,
) -> c_int {
    callback(data, |state| {
        let (mut button, mut x, mut y) = (0, 0.0, 0.0);
        if unsafe { gdk_event_get_button(event, &mut button) } == 0 || button != 1 {
            return 0;
        }
        let Some(tab) = state.tabs.iter_mut().find(|tab| tab.canvas == canvas) else {
            return 0;
        };
        let Some(press) = tab.press.take() else {
            return 0;
        };
        if unsafe { gdk_event_get_coords(event, &mut x, &mut y) } == 0 {
            (x, y) = press.point;
        }
        if press.dragged || (press.point.0 - x).abs().max((press.point.1 - y).abs()) >= 4.0 {
            let point = tab.document_point(x, y);
            let _ = tab.commands.send(Command::ExtendSelection {
                released: true,
                point,
                version: tab.version,
            });
            let _ = tab.commands.send(Command::ReleaseScrollbar);
        } else if !press.multiple {
            state.mouse(canvas, x, y, press.input);
        }
        1
    })
}

extern "C" fn leave_canvas(
    canvas: *mut Widget,
    _event: *const GdkEvent,
    data: *mut c_void,
) -> c_int {
    callback(data, |state| {
        if let Some(scroll) = state
            .tabs
            .iter_mut()
            .find(|tab| tab.canvas == canvas)
            .and_then(|tab| tab.autoscroll.as_mut())
        {
            scroll.point_at(None);
        }
        state.hover(canvas, None);
        0
    })
}

extern "C" fn tab_selected(button: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        if let Some(index) = state
            .tabs
            .iter()
            .position(|tab| tab.ui.as_ref().is_some_and(|ui| ui.selector == button))
        {
            state.select_tab(index);
        }
        0
    });
}

extern "C" fn tab_closed(button: *mut Widget, data: *mut c_void) {
    callback(data, |state| {
        if let Some(index) = state
            .tabs
            .iter()
            .position(|tab| tab.ui.as_ref().is_some_and(|ui| ui.closer == button))
        {
            state.close_at(index);
        }
        0
    });
}

extern "C" fn close_text_dialog(dialog: *mut Widget, _: c_int, _: *mut c_void) {
    unsafe { gtk_widget_destroy(dialog) };
}

extern "C" fn key_press(_window: *mut Widget, event: *const GdkEvent, data: *mut c_void) -> c_int {
    callback(data, |state| {
        if engine::tracing()
            && let Some(i) = state.current()
        {
            let tab = &state.tabs[i];
            tab.trace_paint("input", tab.displayed_paint_sequence);
        }
        let mut key: c_uint = 0;
        let mut modifiers: c_uint = 0;
        if unsafe { gdk_event_get_keyval(event, &mut key) == 0 } {
            return 0;
        }
        unsafe {
            gdk_event_get_state(event, &mut modifiers);
        }
        if key == 0xff1b && state.agent.get().is_some() && state.agent.close_picker() {
            return 1;
        }
        if modifiers & (CONTROL_MASK | MOD1_MASK | META_MASK) == 0
            && let Some(index) = state.current()
            && select_ui::key(&mut state.tabs[index], key)
        {
            return 1;
        }
        if modifiers & (CONTROL_MASK | MOD1_MASK | META_MASK) == 0
            && (key == 0xff1b || state.menu_widgets.has_focus(state.window))
            && state.menu_widgets.handle_key(key)
        {
            return 1;
        }
        if key == 0xff1b
            && let Some(index) = state.current()
        {
            let tab = &mut state.tabs[index];
            if tab.slow_script != 0 {
                tab.commands.stop_script(tab.slow_script);
                return 1;
            }
            if tab.settings_dialog_open {
                let _ = tab
                    .commands
                    .send(Command::DismissSettingsDialog(tab.version));
                return 1;
            }
        }
        if key == 0xff1b
            && let Some(index) = state.current()
            && state.tabs[index].stop_autoscroll()
        {
            return 1;
        }
        let shift = modifiers & SHIFT_MASK != 0;
        if matches!(key, 0xff1b | 0xffc8)
            && let Some(i) = state.current()
            && state.tabs[i].expanded_media
        {
            let _ = state.tabs[i].commands.send(Command::ExitMedia);
            return 1;
        }
        // Resolve browser shortcuts before the canvas can turn them into page
        // navigation, scrolling or editing keys.
        match (
            key,
            modifiers & CONTROL_MASK != 0,
            modifiers & MOD1_MASK != 0,
        ) {
            (0x66 | 0x46, false, true) if !shift => state.open_browser_menu(),
            (0x66 | 0x46, true, false) => state.find_selection(),
            (0xffc9, false, false) => state.open_developer_console(),
            (0x69 | 0x49 | 0x6a | 0x4a, true, false) if shift => state.open_developer_console(),
            (0x6a | 0x4a, true, false) => state.toggle_downloads(),
            (0xffff, true, false) if shift => state.show_clear_data(),
            (0xffc0, _, false) | (0x67 | 0x47, true, false) => {
                if state.find_open {
                    state.step_find(if shift {
                        find::Direction::Previous
                    } else {
                        find::Direction::Next
                    });
                } else {
                    state.open_find();
                }
            }
            (0xff0d | 0xff8d, false, false)
                if shift
                    && state.find_open
                    && state
                        .find_widgets
                        .as_ref()
                        .is_some_and(|w| unsafe { gtk_widget_has_focus(w.entry) != 0 }) =>
            {
                state.step_find(find::Direction::Previous);
            }
            (0xff1b, _, _)
                if state
                    .tab_search
                    .as_ref()
                    .is_some_and(tab_search::Widgets::close_if_open)
                    || state.library_widgets.close_if_open()
                    || state.extension_widgets.close_if_open()
                    || state.downloads.close_if_open()
                    || close_visible_panel(state.site_popover) => {}
            (0xff1b, _, _) if state.cancel_address_edit() => {}
            (0xff1b, _, _) if state.find_open => state.close_find(),
            (0x6b | 0x4b | 0x65 | 0x45, true, false) => state.focus_search(),
            (0x6e | 0x4e, true, false) => state.new_window(shift),
            (0xff55, true, false) if shift => state.move_tab(false),
            (0xff56, true, false) if shift => state.move_tab(true),
            (0xff55 | 0xff56, true, false) => state.cycle_tab(key == 0xff55),
            (0x6c | 0x4c, true, _) | (0x64 | 0x44, false, true) => state.focus_address(),
            (0xff0d | 0xff8d, false, true)
                if state.modules.tabs && unsafe { gtk_widget_has_focus(state.address) } != 0 =>
            {
                let address = unsafe { read_c_string(gtk_entry_get_text(state.address)) };
                state.create(address);
            }
            (0xff50, false, true) => state.navigate(Action::Address(String::new(), None)),
            (0x75 | 0x55, true, false) if !shift => state.page_source(false),
            (0x73 | 0x53, true, false) if !shift => state.page_source(true),
            (0x70 | 0x50, true, false) if !shift => state.print_page(),
            (0x74 | 0x54, true, _) if shift => state.reopen_tab(),
            (0x74 | 0x54, true, _) => state.create(String::new()),
            (0x61 | 0x41, true, false) if shift => state.toggle_tab_search(),
            (0x2c, true, _) => state.open_settings(),
            (0xff09 | 0xfe20, true, _) => state.cycle_tab(shift),
            (0x31..=0x39, true, _) => state.select_numbered_tab((key - 0x30) as usize),
            (0x64 | 0x44, true, false) if shift => {
                if state.modules.tabs {
                    state.bookmark_tabs();
                }
            }
            (0x64 | 0x44, true, false) => state.toggle_bookmark(),
            (0x62 | 0x42, true, false) if shift => state.toggle_bookmarks_bar(),
            (0x6f | 0x4f, true, _) if shift => state.open_library(false),
            (0x68 | 0x48, true, _) => state.open_library(true),
            (0x77 | 0x57, true, _) => state.close(),
            (0x2b | 0x3d | 0xffab, true, false) => state.change_zoom(1),
            (0x2d | 0xffad, true, false) => state.change_zoom(-1),
            (0x30 | 0xffb0, true, false) => state.change_zoom(0),
            (0x72 | 0x52, true, _) if shift => state.navigate(Action::ReloadUncached),
            (0xffc2, true, _) => state.navigate(Action::ReloadUncached),
            (0x72 | 0x52, true, _) | (0xffc2, _, _) => state.navigate(Action::Reload),
            (0xff51, _, true) | (0x1008ff26, _, _) => state.navigate(Action::Back),
            (0xff53, _, true) | (0x1008ff27, _, _) => state.navigate(Action::Forward),
            (0xff1b, _, _) if state.loading => state.stop(),
            (0xffc8, _, _) => state.toggle_fullscreen(),
            _ => return page_input::handle(state, event, key, modifiers, false).into(),
        }
        1
    })
}

macro_rules! action {
    ($name:ident, $operation:expr) => {
        extern "C" fn $name(_widget: *mut Widget, data: *mut c_void) {
            callback(data, |state| {
                $operation(state);
                0
            });
        }
    };
}

action!(go, State::go);
action!(toggle_split, State::toggle_split);
action!(open_workspaces, State::open_workspaces);
action!(open_settings, State::open_settings);
action!(open_home, |state: &mut State| state
    .navigate(Action::Address(String::new(), None)));
action!(back, |state: &mut State| state.navigate(Action::Back));
action!(forward, |state: &mut State| state.navigate(Action::Forward));
action!(reload, State::reload_or_stop);
action!(new_tab, |state: &mut State| state.create(String::new()));
action!(search_tabs, State::toggle_tab_search);
action!(reset_zoom, |state: &mut State| state.change_zoom(0));
action!(zoom_out, |state: &mut State| state.change_zoom(-1));
action!(zoom_in, |state: &mut State| state.change_zoom(1));

static PRIVATE_MODE: AtomicBool = AtomicBool::new(false);

#[cfg(test)]
mod private_tests {
    #[test]
    fn private_profile_neither_reads_nor_writes_normal_settings() {
        const CHILD: &str = "KAZE_PRIVATE_PROFILE_TEST_CHILD";
        if std::env::var_os(CHILD).is_some() {
            let root = super::profile_directory().unwrap();
            super::PRIVATE_MODE.store(true, std::sync::atomic::Ordering::Relaxed);
            assert!(super::profile_directory().is_none());
            assert!(super::page_profile_directory().is_none());
            let settings = crate::browser::settings::Settings::load();
            assert_eq!(settings.theme, crate::browser::settings::Theme::Dark);
            assert!(!settings.ai_sidebar);
            settings.save();
            assert!(
                !root.exists(),
                "private mode must not create the normal profile"
            );
            return;
        }
        let directory = tempfile::tempdir().unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "desktop::private_tests::private_profile_neither_reads_nor_writes_normal_settings",
            ])
            .env(CHILD, "1")
            .env_remove("KAZE_PRIVATE")
            .env("XDG_DATA_HOME", directory.path())
            .env("LOCALAPPDATA", directory.path())
            .status()
            .unwrap();
        assert!(status.success());
    }
}

pub(crate) fn is_private() -> bool {
    PRIVATE_MODE.load(Ordering::Relaxed) || std::env::var_os("KAZE_PRIVATE").is_some()
}

pub(crate) fn profile_directory() -> Option<std::path::PathBuf> {
    if is_private() {
        return None;
    }
    #[cfg(not(windows))]
    let directory = std::env::var_os("XDG_DATA_HOME")
        .map(std::path::PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(std::path::PathBuf::from)
                .filter(|path| path.is_absolute())
                .map(|home| home.join(".local/share"))
        });
    #[cfg(windows)]
    let directory = std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .filter(|path| path.is_absolute());
    // The product name is not a profile format change. Keep existing data in place.
    directory.map(|directory| directory.join("kaze"))
}

pub(crate) fn page_profile_directory() -> Option<std::path::PathBuf> {
    if is_private() {
        return None;
    }
    #[cfg(not(windows))]
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--engine-worker")
    {
        return std::env::args_os().nth(2).map(std::path::PathBuf::from);
    }
    match resolve_page_profile(profile_directory().as_deref()) {
        Ok(profile) => profile,
        Err(error) => {
            eprintln!("Hayate page data directory: {error}");
            None
        }
    }
}

fn resolve_page_profile(
    root: Option<&std::path::Path>,
) -> std::io::Result<Option<std::path::PathBuf>> {
    #[cfg(windows)]
    if let Some(root) = root {
        return crate::sandbox::page_directory(root);
    }
    #[cfg(not(windows))]
    if let Some(root) = root {
        return profile::page_directory(root).map(Some);
    }
    Ok(None)
}

// Chrome colors do not replace the page's HTML/CSS control styles.
unsafe fn load_chrome_style(provider: *mut Widget, settings: &Settings) {
    use crate::browser::settings::AppearanceStyle;
    let dark = settings.theme == Theme::Dark;
    unsafe {
        let settings = gtk_settings_get_default();
        if !settings.is_null() {
            g_object_set(
                settings,
                c"gtk-application-prefer-dark-theme".as_ptr(),
                c_int::from(dark),
                ptr::null::<std::ffi::c_char>(),
            );
        }
    }
    let base = include_str!("chrome.css");
    let dark_css = if dark {
        include_str!("chrome-dark.css")
    } else {
        ""
    };
    let classic = match (settings.appearance_style, dark) {
        (AppearanceStyle::Classic, false) => include_str!("chrome-classic.css"),
        (AppearanceStyle::Classic, true) => include_str!("chrome-classic-dark.css"),
        _ => "",
    };
    let css = dpi::stylesheet([base, dark_css, classic].join("\n"), dpi::factor())
        .replace("/*UI_FONT*/", &settings.ui_font.css(true));
    unsafe {
        gtk_css_provider_load_from_data(
            provider,
            css.as_ptr().cast(),
            css.len() as isize,
            ptr::null_mut(),
        );
    }
}

fn settings_stamp(path: Option<&std::path::Path>) -> Option<std::time::SystemTime> {
    path.and_then(|path| {
        std::fs::metadata(path)
            .and_then(|metadata| metadata.modified())
            .ok()
    })
}

#[cfg(test)]
#[test]
fn encrypted_connection_uses_the_lock_asset() {
    assert!(matches!(
        connection_indicator(ConnectionSecurity::Encrypted).0,
        Icon::Lock
    ));
    assert!(matches!(
        connection_indicator(ConnectionSecurity::Unencrypted).0,
        Icon::LockOpen
    ));
}

fn connection_indicator(security: ConnectionSecurity) -> (Icon, &'static CStr, &'static CStr) {
    match security {
        ConnectionSecurity::Encrypted => (
            Icon::Lock,
            crate::ui!(c"HTTPS（暗号化）", c"HTTPS (encrypted)"),
            crate::ui!(
                c"証明書: 有効（TLS で検証済み）",
                c"Certificate: valid (verified by TLS)"
            ),
        ),
        ConnectionSecurity::Unencrypted => (
            Icon::LockOpen,
            crate::ui!(c"保護されていない通信", c"Insecure connection"),
            crate::ui!(c"証明書: なし", c"Certificate: none"),
        ),
        ConnectionSecurity::Internal => (
            Icon::Tab,
            crate::ui!(c"Hayate 内部ページ", c"Internal Hayate page"),
            crate::ui!(c"証明書: 対象外", c"Certificate: not applicable"),
        ),
        ConnectionSecurity::Unconfirmed => (
            Icon::Link,
            crate::ui!(c"接続未確認", c"Unverified connection"),
            crate::ui!(c"証明書: 未確認", c"Certificate: unverified"),
        ),
    }
}

unsafe fn style_class(widget: *mut Widget, class: &CStr) {
    unsafe { gtk_style_context_add_class(gtk_widget_get_style_context(widget), class.as_ptr()) };
}

#[cfg(windows)]
fn configure_bundled_gtk() -> Option<std::path::PathBuf> {
    // Scale chrome explicitly and keep GTK from enlarging the page canvas.
    unsafe { std::env::set_var("GDK_SCALE", "1") };
    let exe = std::env::current_exe().ok()?;
    let share = exe.parent()?.parent()?.join("share");
    let schemas = share.join("glib-2.0/schemas");
    if schemas.join("gschemas.compiled").is_file()
        && std::env::var_os("GSETTINGS_SCHEMA_DIR").is_none()
    {
        // Setting a process environment variable is thread-safe on Windows.
        unsafe { std::env::set_var("GSETTINGS_SCHEMA_DIR", schemas) };
    }
    Some(share)
}

fn install_application_icon() {
    let png = include_bytes!("../../packaging/hayate-icon.png");
    // The stream borrows static bytes, and GTK retains its own icon reference.
    unsafe {
        let stream = g_memory_input_stream_new_from_data(png.as_ptr(), png.len() as isize, None);
        let icon = gdk_pixbuf_new_from_stream(stream, ptr::null_mut(), ptr::null_mut());
        g_object_unref(stream);
        if !icon.is_null() {
            gtk_window_set_default_icon(icon);
            g_object_unref(icon);
        }
    }
}

/// Runs GTK on the calling thread, which must be the application's main thread.
pub fn run_private(addresses: Vec<String>) -> Result<(), String> {
    PRIVATE_MODE.store(true, Ordering::Relaxed);
    crate::diagnostics::disable_for_private();
    run(addresses)
}

fn open_library(profile: Option<&std::path::Path>) -> rusqlite::Result<library::Library> {
    library::Library::open(
        profile
            .as_ref()
            .map(|directory| directory.join("browsing.sqlite3"))
            .as_deref(),
    )
    .or_else(|error| {
        crate::ui_eprintln!(
            "閲覧データを開けません: {error}",
            "Could not open browsing data: {error}"
        );
        library::Library::open(None)
    })
}

pub fn run(addresses: Vec<String>) -> Result<(), String> {
    let _ = Settings::load();
    #[cfg(windows)]
    let gtk_share = configure_bundled_gtk();
    let profile = profile_directory();
    let page_profile =
        resolve_page_profile(profile.as_deref()).map_err(|error| error.to_string())?;
    let cookies = match profile.as_ref() {
        Some(profile) => crate::browser::cookies::CookieJar::shared_profile(profile)
            .map_err(|error| error.to_string())?,
        None => Arc::default(),
    };
    let library = open_library(profile.as_deref()).map_err(|error| error.to_string())?;
    unsafe {
        crate::fonts::initialize();
        #[cfg(windows)]
        crate::fonts::register_ui_font();
        g_set_application_name(c"Hayate".as_ptr());
        if gtk_init_check(ptr::null_mut(), ptr::null_mut()) == 0 {
            return Err(crate::ui!(
                "ディスプレイに接続できません。",
                "Could not connect to the display."
            )
            .to_string());
        }
        #[cfg(windows)]
        if let Some(icons) = gtk_share
            .map(|share| share.join("icons"))
            .filter(|path| path.is_dir())
        {
            gtk_icon_theme_append_search_path(
                gtk_icon_theme_get_default(),
                ctext(&icons.to_string_lossy()).as_ptr(),
            );
        }
        let settings = Settings::load();
        let (restore, snapshot) = if settings.modules.tabs
            && settings.modules.restore
            && addresses.is_empty()
            && let Some(directory) = &profile
        {
            match restore::Store::open(&directory.join("session.sqlite3")) {
                Ok((store, snapshot)) => (Some(store), snapshot),
                Err(error) => {
                    crate::ui_eprintln!(
                        "タブの状態を読み取れません: {error}",
                        "Could not read tab state: {error}"
                    );
                    (None, restore::Snapshot::default())
                }
            }
        } else {
            (None, restore::Snapshot::default())
        };
        let show_setup =
            Settings::path().is_some() && !settings.setup_complete && addresses.is_empty();
        let style_provider = gtk_css_provider_new();
        load_chrome_style(style_provider, &settings);
        let screen = gdk_screen_get_default();
        gtk_style_context_add_provider_for_screen(screen, style_provider, 600);
        install_application_icon();
        let window = make_window(
            profile,
            page_profile,
            cookies,
            Arc::default(),
            library,
            restore,
            style_provider,
            (dpi::px(1200), dpi::px(820)),
        );
        show_window(&window.state);
        {
            let mut state = window.state.borrow_mut();
            if !snapshot.tabs.is_empty() {
                // Start the selected page first. Inactive restored tabs do not
                // compete for network and layout work until they are selected.
                for (index, tab) in snapshot.tabs.into_iter().enumerate() {
                    let before = state.tabs.len();
                    let address = tab.address;
                    state.add_tab(
                        Action::Address(address.clone(), Some(tab.scroll)),
                        tab.zoom,
                        Some((address, tab.scroll)),
                        index == snapshot.selected,
                    );
                    if state.tabs.len() > before {
                        state.tabs[before].organization = tab.organization;
                        state.tabs[before].update_tab_label();
                    }
                }
                // add_tab refreshed the headers before the saved group was applied.
                state.shown_tab = None;
                state.select_tab(snapshot.selected);
            } else if addresses.is_empty() && !show_setup {
                state.create(String::new());
            } else {
                let mut batch = addresses
                    .into_iter()
                    .take(if state.modules.tabs {
                        state.tab_limit
                    } else {
                        1
                    })
                    .peekable();
                let queue = batch.len() > STARTUP_PARALLELISM;
                while let Some(address) = batch.next() {
                    if queue
                        && batch.peek().is_some()
                        && (address.starts_with("https://") || address.starts_with("http://"))
                    {
                        let zoom = state.default_zoom;
                        state.add_tab(
                            Action::Address(address.clone(), None),
                            zoom,
                            Some((address, 0.0)),
                            false,
                        );
                        if let Some(tab) = state.tabs.last_mut() {
                            tab.queued_open = true;
                            tab.restored_scroll = None;
                            tab.update_tab_label();
                        }
                    } else {
                        let zoom = state.default_zoom;
                        state.add_tab(local_file::input(address, true), zoom, None, true);
                    }
                }
            }
            if show_setup {
                if let Some(index) = state
                    .tabs
                    .iter()
                    .position(|tab| tab.committed == "hayate:settings?setup=1")
                {
                    state.select_tab(index);
                } else {
                    state.create("hayate:settings?setup=1".into());
                }
            }
            if let Some(index) = state.current()
                && (!state.tabs[index].address.is_empty()
                    || !state.tabs[index].committed.is_empty())
            {
                gtk_widget_grab_focus(state.tabs[index].canvas);
            }
        }
        WINDOWS.with(|windows| windows.borrow_mut().push(window));
        gtk_main();
        for window in WINDOWS.with(|windows| std::mem::take(&mut *windows.borrow_mut())) {
            let widget = {
                let state = window.state.borrow();
                state.alive.then_some(state.window)
            };
            if let Some(widget) = widget {
                gtk_widget_destroy(widget);
            }
        }
        gtk_style_context_remove_provider_for_screen(screen, style_provider);
        g_object_unref(style_provider.cast());
    }
    Ok(())
}

unsafe fn make_window(
    profile: Option<std::path::PathBuf>,
    page_profile: Option<std::path::PathBuf>,
    cookies: Arc<crate::browser::cookies::CookieJar>,
    private_storage: Arc<crate::browser::storage::Store>,
    library: library::Library,
    restore: Option<restore::Store>,
    style_provider: *mut Widget,
    size: (c_int, c_int),
) -> OpenWindow {
    let mut settings = Settings::load();
    crate::diagnostics::set_module_enabled(settings.modules.diagnostics);
    settings.prewarm_tabs &= settings.modules.tabs;
    let settings_path = Settings::path();
    unsafe {
        let window = gtk_window_new(TOPLEVEL);
        style_class(window, c"hayate-shell");
        gtk_window_set_default_size(window, size.0, size.1);
        let layout = gtk_box_new(BOX_VERTICAL, 0);
        let titlebar = gtk_header_bar_new();
        let content = gtk_box_new(BOX_HORIZONTAL, 0);
        let mut tab_bar = tab_bar::Widgets::new(titlebar, content);
        tab_bar.set_column_width(settings.vertical_tab_width);

        let toolbar = gtk_box_new(BOX_HORIZONTAL, 4);
        gtk_widget_set_name(toolbar, c"hayate-toolbar".as_ptr());
        let back_button = Icon::Back.button(icon::tip_back());
        let forward_button = Icon::Forward.button(icon::tip_forward());
        let reload_button = Icon::Refresh.button(crate::ui!(
            c"再読み込み (Ctrl+R / F5、キャッシュを消去: Ctrl+Shift+R / Ctrl+F5)",
            c"Reload (Ctrl+R / F5), bypass cache (Ctrl+Shift+R / Ctrl+F5)"
        ));
        let omnibox = gtk_overlay_new();
        let entry = gtk_entry_new();
        gtk_widget_set_name(entry, c"hayate-address".as_ptr());

        gtk_entry_set_progress_pulse_step(entry, 0.08);
        gtk_entry_set_width_chars(entry, 12);
        let navigation = gtk_box_new(BOX_HORIZONTAL, 2);
        for widget in [back_button, forward_button, reload_button] {
            style_class(widget, c"hayate-tool-button");
            gtk_box_pack_start(navigation, widget, 0, 0, 0);
        }
        gtk_box_pack_start(toolbar, navigation, 0, 0, 0);
        let home_button = Icon::Home.button(icon::tip_home());
        style_class(home_button, c"hayate-tool-button");
        gtk_box_pack_start(toolbar, home_button, 0, 0, 0);
        let shown_connection = ConnectionSecurity::Unconfirmed;
        let (connection_icon, description, _) = connection_indicator(shown_connection);
        let site_tooltip = ctext(&crate::ui_format!(
            "サイト情報 · {}",
            "Site information · {}",
            description.to_string_lossy()
        ));
        let connection_button = connection_icon.button(&site_tooltip);
        gtk_widget_set_name(connection_button, c"hayate-connection".as_ptr());
        style_class(connection_button, c"flat");
        style_class(connection_button, c"hayate-tool-button");
        gtk_widget_set_halign(connection_button, ALIGN_START);
        gtk_widget_set_valign(connection_button, ALIGN_CENTER);
        gtk_widget_set_margin_start(connection_button, 4);
        let site_popover = gtk_popover_new(connection_button);
        gtk_widget_set_name(site_popover, c"hayate-site-popover".as_ptr());
        let site_box = gtk_box_new(BOX_VERTICAL, 6);
        let site_title = gtk_label_new(c"".as_ptr());
        gtk_widget_set_name(site_title, c"hayate-site-title".as_ptr());
        let site_detail = gtk_label_new(c"".as_ptr());
        let site_cert = gtk_label_new(c"".as_ptr());
        for label in [site_title, site_detail, site_cert] {
            gtk_label_set_xalign(label, 0.0);
            gtk_box_pack_start(site_box, label, 0, 0, 0);
        }
        gtk_box_pack_start(site_box, gtk_separator_new(BOX_HORIZONTAL), 0, 0, 3);
        let capture_button = action_button(crate::ui!(c"キャプチャを停止", c"Stop capture"));
        style_class(capture_button, c"hayate-tool-button");
        style_class(capture_button, c"hayate-capture-active");
        gtk_box_pack_start(toolbar, capture_button, 0, 0, 0);
        let display_button = action_button(crate::ui!(c"画面共有を停止", c"Stop screen sharing"));
        style_class(display_button, c"hayate-tool-button");
        style_class(display_button, c"hayate-capture-active");
        gtk_widget_set_no_show_all(display_button, 1);
        gtk_box_pack_start(toolbar, display_button, 0, 0, 0);
        let site_permissions = site_ui::Widgets::new(
            site_box,
            connection_button,
            profile_directory().as_deref(),
            capture_button,
            display_button,
        );
        gtk_box_pack_start(site_box, gtk_separator_new(BOX_HORIZONTAL), 0, 0, 3);
        let site_data_heading = gtk_label_new(crate::ui!(c"サイトデータ", c"Site data").as_ptr());
        gtk_widget_set_name(site_data_heading, c"hayate-permissions-title".as_ptr());
        gtk_label_set_xalign(site_data_heading, 0.0);
        gtk_box_pack_start(site_box, site_data_heading, 0, 0, 2);
        let site_data_button =
            action_button(crate::ui!(c"サイトデータを消去…", c"Clear site data…"));
        gtk_box_pack_start(site_box, site_data_button, 0, 0, 0);
        gtk_container_add(site_popover, site_box);
        gtk_widget_show_all(site_box);
        gtk_container_add(omnibox, entry);
        gtk_overlay_add_overlay(omnibox, connection_button);
        let address_slot = gtk_box_new(BOX_HORIZONTAL, 0);
        gtk_box_pack_start(address_slot, omnibox, 1, 1, 0);
        gtk_box_pack_start(toolbar, address_slot, 1, 1, 0);
        let tools = gtk_box_new(BOX_HORIZONTAL, 2);
        gtk_box_pack_start(toolbar, tools, 0, 0, 0);
        let extension_widgets = Default::default();
        let downloads = Default::default();
        let password_button = Icon::Lock.button(icon::tip_lock());
        style_class(password_button, c"hayate-tool-button");
        gtk_box_pack_start(tools, password_button, 0, 0, 0);
        let menu_widgets = menu_ui::Widgets::new(toolbar);
        let settings_button = Icon::Settings.button(icon::tip_settings());
        style_class(settings_button, c"hayate-tool-button");
        gtk_box_pack_start(toolbar, settings_button, 0, 0, 0);
        let library_widgets = library_ui::LibraryWidgets::new(entry, omnibox, menu_widgets.button);
        let tab_search = None;

        let surface = gtk_overlay_new();
        let page_host = gtk_box_new(BOX_HORIZONTAL, 0);
        gtk_container_add(surface, page_host);
        let status = gtk_label_new(c"".as_ptr());
        gtk_widget_set_name(status, c"hayate-status".as_ptr());
        gtk_widget_set_halign(status, ALIGN_START);
        gtk_widget_set_valign(status, ALIGN_END);
        gtk_label_set_ellipsize(status, 3);
        gtk_label_set_max_width_chars(status, 85);
        gtk_overlay_add_overlay(surface, status);
        gtk_overlay_set_overlay_pass_through(surface, status, 1);
        {
            gtk_widget_set_name(titlebar, c"hayate-window-titlebar".as_ptr());
            gtk_header_bar_set_has_subtitle(titlebar, 0);
            gtk_header_bar_set_show_close_button(titlebar, 1);
            #[cfg(windows)]
            gtk_header_bar_set_decoration_layout(titlebar, c":minimize,maximize,close".as_ptr());
            gtk_window_set_titlebar(window, titlebar);
        }
        gtk_box_pack_start(layout, toolbar, 0, 0, 0);
        gtk_box_pack_start(content, surface, 1, 1, 0);
        tab_bar.set_position(settings.tab_bar_position);
        gtk_box_pack_start(layout, content, 1, 1, 0);
        gtk_container_add(window, layout);
        let state = Rc::new(RefCell::new(State {
            layout,
            toolbar,
            address_slot,
            omnibox,
            page_host,
            modules: settings.modules,
            single_page_links: settings.single_page_links,
            settings_button,
            home_button,
            split: None,
            profile: profile.clone(),
            package_smoke_report: std::env::var_os("KAZE_PACKAGE_SMOKE_REPORT").map(Into::into),
            updates: updates::Updates::new(profile.clone()),
            cookies,
            private_storage,
            data_dialog: None,
            spare_engine: None,
            next_spare: settings
                .prewarm_tabs
                .then(|| Instant::now() + Duration::from_secs(2)),
            prewarm_tabs: settings.prewarm_tabs,
            tab_limit: usize::from(settings.tab_limit),
            discard_after_minutes: settings.discard_after_minutes,
            window,
            page_overlay: surface,
            content,
            connection_button,
            shown_connection: (shown_connection, false),
            site_popover,
            site_title,
            site_detail,
            site_cert,
            site_data_button,
            site_data_target: None,
            site_permissions,
            notebook: ptr::null_mut(),
            tab_bar,
            horizontal_tab_width: settings.horizontal_tab_width,
            vertical_tab_width: settings.vertical_tab_width,
            address: entry,
            status,
            back: back_button,
            forward: forward_button,
            reload: reload_button,
            extension_profile: page_profile,
            extension_widgets,
            shown_zoom: 100,
            tabs: Vec::new(),
            next_tab: 0,
            shown_tab: None,
            loading: false,
            shown_address: None,
            show_full_url: settings.show_full_url,
            callbacks: ptr::null_mut(),
            alive: true,
            fullscreen: false,
            media_fullscreen: false,
            library,
            library_widgets,
            menu_widgets,
            password_button,
            password_save_ready: false,
            tools,
            agent: Default::default(),
            tab_search,
            tab_hover: None,
            context_popup: None,
            tab_popup: None,
            workspace_popup: None,
            style_provider,
            theme: settings.theme,
            ui_font: settings.ui_font.clone(),
            appearance_style: settings.appearance_style,
            default_zoom: settings.zoom,
            bookmarks_bar: settings.bookmarks_bar,
            bookmarks_dirty: false,
            english_ui: crate::ui::english(),
            settings_stamp: settings_stamp(settings_path.as_deref()),
            settings_path,
            next_settings_check: Instant::now() + Duration::from_millis(400),
            next_drag_layout: Instant::now(),
            frame_period: 16_667,
            last_frame_poll: None,
            find_widgets: None,
            find_open: false,
            find_query: String::new(),
            downloads,
            restore,
            next_save: Instant::now() + Duration::from_secs(1),
        }));
        let callbacks = Box::new(CallbackTarget(RefCell::new(Rc::downgrade(&state))));
        let data = callbacks.pointer();
        {
            let mut state = state.borrow_mut();
            state.callbacks = data;
            state.library_widgets.connect(data);
            state.menu_widgets.connect(data);
            state.sync_sidebar(&settings);

            let state = &mut *state;

            state
                .library_widgets
                .set_bar_appearance(settings.bookmark_bar_compact, settings.bookmark_label_width);
            state
                .library_widgets
                .set_search_engine(settings.search_engine);
            state.sync_modules();
            state.library_refresh();
        }
        for (widget, signal, handler) in [
            (window, c"destroy", destroy as *const c_void),
            (window, c"size-allocate", window_resized as *const c_void),
            (window, c"delete-event", delete_event as *const c_void),
            (window, c"key-press-event", key_press as *const c_void),
            (
                window,
                c"key-release-event",
                page_input::release as *const c_void,
            ),
            (window, c"button-press-event", window_press as *const c_void),
            (entry, c"activate", go as *const c_void),
            (settings_button, c"clicked", open_settings as *const c_void),
            (home_button, c"clicked", open_home as *const c_void),
            (entry, c"button-press-event", address_press as *const c_void),
            (back_button, c"clicked", back as *const c_void),
            (back_button, c"clicked", dismiss as *const c_void),
            (forward_button, c"clicked", forward as *const c_void),
            (forward_button, c"clicked", dismiss as *const c_void),
            (
                connection_button,
                c"clicked",
                show_site_panel as *const c_void,
            ),
            (
                site_data_button,
                c"clicked",
                show_site_data as *const c_void,
            ),
            (reload_button, c"clicked", reload as *const c_void),
            (reload_button, c"clicked", dismiss as *const c_void),
            (
                password_button,
                c"clicked",
                password_ui::open as *const c_void,
            ),
        ] {
            connect(widget, signal, handler, data);
        }
        state.borrow().site_permissions.connect(data);
        let outside_click = gtk_gesture_multi_press_new(window);
        gtk_gesture_single_set_button(outside_click, 0);
        gtk_event_controller_set_propagation_phase(outside_click, 1);
        connect(
            outside_click,
            c"pressed",
            capture_press as *const c_void,
            data,
        );
        g_object_set_data_full(
            window,
            c"hayate-window-click".as_ptr(),
            outside_click.cast(),
            Some(g_object_unref),
        );
        OpenWindow {
            state,
            _callbacks: callbacks,
            timer: g_timeout_add(POLL_INTERVAL.as_millis() as u32, timer, data),
            playout_timer: crate::browser::rtc_document::configured_origin()
                .map(|_| g_timeout_add(10, rtc_playout_timer, data)),
        }
    }
}

unsafe fn show_window(state: &RefCell<State>) {
    let window = state.borrow().window;
    unsafe {
        gtk_widget_show_all(window);
        state.borrow_mut().sync_modules();
        state.borrow().site_permissions.hide_capture_indicator();
        let state = state.borrow();
        if let Some(widgets) = &state.find_widgets {
            gtk_widget_set_visible(widgets.bar, state.find_open.into());
        }
    }
}

#[cfg(windows)]
pub(crate) fn check_installed_page_protocol() -> std::io::Result<()> {
    engine::check_installed_protocol()
}

#[doc(hidden)]
pub fn run_cookie_service() -> std::io::Result<()> {
    let profile = profile_directory().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "Hayate profile is unavailable",
        )
    })?;
    crate::browser::cookies::service::serve(&profile)
}

pub fn run_engine_worker(arguments: &[std::ffi::OsString]) -> std::io::Result<()> {
    engine::run_worker(arguments)
}
