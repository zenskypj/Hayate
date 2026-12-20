//! Small subset of the GTK 3, GDK, and GLib C APIs used by the desktop shell.

use std::ffi::{CStr, c_char, c_double, c_int, c_uint, c_ulong, c_void};

#[repr(C)]
pub(super) struct Widget {
    _opaque: [u8; 0],
}
#[repr(C)]
pub(super) struct Adjustment {
    _opaque: [u8; 0],
}
#[repr(C)]
pub(super) struct GdkEvent {
    _opaque: [u8; 0],
}
#[repr(C)]
pub(super) struct GdkWindow {
    _opaque: [u8; 0],
}
#[repr(C)]
pub(super) struct GdkCursor {
    _opaque: [u8; 0],
}

#[repr(C)]
pub(super) struct PangoAttribute {
    klass: *const c_void,
    pub start_index: c_uint,
    pub end_index: c_uint,
}

#[cfg_attr(
    not(windows),
    link(name = "libpango-1.0.so.0", kind = "dylib", modifiers = "+verbatim")
)]
#[cfg_attr(windows, link(name = "libpango-1.0-0", kind = "raw-dylib"))]
unsafe extern "C" {
    pub(super) fn pango_attr_list_new() -> *mut c_void;
    pub(super) fn pango_attr_list_unref(attrs: *mut c_void);
    pub(super) fn pango_attr_list_insert(attrs: *mut c_void, attribute: *mut PangoAttribute);
    pub(super) fn pango_attr_weight_new(weight: c_int) -> *mut PangoAttribute;
}

#[repr(C)]
pub(super) struct TreeIter {
    stamp: c_int,
    data: [*mut c_void; 3],
}

#[repr(C)]
pub(super) struct GList {
    pub data: *mut c_void,
    pub next: *mut GList,
    pub prev: *mut GList,
}

#[repr(C)]
pub(super) struct SList {
    pub data: *mut c_void,
    pub next: *mut SList,
}

pub(super) const BOX_HORIZONTAL: c_int = 0;
pub(super) const BOX_VERTICAL: c_int = 1;
pub(super) const ALIGN_START: c_int = 1;
pub(super) const ALIGN_END: c_int = 2;
pub(super) const ALIGN_CENTER: c_int = 3;
pub(super) const TOPLEVEL: c_int = 0;
pub(super) const POLICY_NEVER: c_int = 2;
pub(super) const POLICY_AUTOMATIC: c_int = 1;
pub(super) const BUTTON_PRESS_MASK: c_int = 1 << 8;
pub(super) const BUTTON_RELEASE_MASK: c_int = 1 << 9;
pub(super) const POINTER_MOTION_MASK: c_int = 1 << 2;
pub(super) const LEAVE_NOTIFY_MASK: c_int = 1 << 13;
pub(super) const SCROLL_MASK: c_int = 1 << 21;
pub(super) const SMOOTH_SCROLL_MASK: c_int = 1 << 23;
pub(super) const SHIFT_MASK: c_uint = 1;
pub(super) const CONTROL_MASK: c_uint = 1 << 2;
pub(super) const MOD1_MASK: c_uint = 1 << 3;
pub(super) const META_MASK: c_uint = (1 << 26) | (1 << 28);

#[repr(C)]
pub(super) struct GdkRectangle {
    pub x: c_int,
    pub y: c_int,
    pub width: c_int,
    pub height: c_int,
}

#[repr(C)]
pub(super) struct GdkRgba {
    pub red: c_double,
    pub green: c_double,
    pub blue: c_double,
    pub alpha: c_double,
}

#[cfg_attr(
    not(windows),
    link(name = "libgtk-3.so.0", kind = "dylib", modifiers = "+verbatim")
)]
#[cfg_attr(windows, link(name = "libgtk-3-0", kind = "raw-dylib"))]
unsafe extern "C" {
    pub(super) fn gtk_init_check(argc: *mut c_int, argv: *mut *mut *mut c_char) -> c_int;
    pub(super) fn gtk_css_provider_new() -> *mut Widget;
    pub(super) fn gtk_settings_get_default() -> *mut Widget;
    #[cfg(windows)]
    pub(super) fn gtk_icon_theme_get_default() -> *mut Widget;
    #[cfg(windows)]
    pub(super) fn gtk_icon_theme_append_search_path(theme: *mut Widget, path: *const c_char);
    pub(super) fn gtk_css_provider_load_from_data(
        provider: *mut Widget,
        data: *const c_char,
        length: isize,
        error: *mut *mut c_void,
    ) -> c_int;
    pub(super) fn gtk_style_context_add_provider_for_screen(
        screen: *mut Widget,
        provider: *mut Widget,
        priority: c_uint,
    );
    pub(super) fn gtk_style_context_remove_provider_for_screen(
        screen: *mut Widget,
        provider: *mut Widget,
    );
    pub(super) fn gtk_widget_get_style_context(widget: *mut Widget) -> *mut Widget;
    pub(super) fn gtk_style_context_get_color(
        context: *mut Widget,
        state: c_uint,
        color: *mut GdkRgba,
    );
    pub(super) fn gtk_widget_get_state_flags(widget: *mut Widget) -> c_uint;
    pub(super) fn gtk_widget_get_parent(widget: *mut Widget) -> *mut Widget;
    pub(super) fn gtk_widget_get_accessible(widget: *mut Widget) -> *mut Widget;
    pub(super) fn gtk_style_context_add_class(context: *mut Widget, class: *const c_char);
    pub(super) fn gtk_style_context_remove_class(context: *mut Widget, class: *const c_char);
    pub(super) fn gtk_widget_set_name(widget: *mut Widget, name: *const c_char);
    pub(super) fn gtk_widget_set_visible(widget: *mut Widget, visible: c_int);
    pub(super) fn gtk_widget_set_no_show_all(widget: *mut Widget, no_show_all: c_int);
    pub(super) fn gtk_button_new() -> *mut Widget;
    pub(super) fn gtk_check_button_new_with_label(label: *const c_char) -> *mut Widget;
    pub(super) fn gtk_toggle_button_set_active(button: *mut Widget, active: c_int);
    pub(super) fn gtk_toggle_button_get_active(button: *mut Widget) -> c_int;
    pub(super) fn gtk_flow_box_new() -> *mut Widget;
    pub(super) fn gtk_flow_box_set_selection_mode(widget: *mut Widget, mode: c_int);
    pub(super) fn gtk_flow_box_set_min_children_per_line(widget: *mut Widget, count: c_uint);
    pub(super) fn gtk_flow_box_set_max_children_per_line(widget: *mut Widget, count: c_uint);
    pub(super) fn gtk_flow_box_insert(widget: *mut Widget, child: *mut Widget, position: c_int);
    pub(super) fn gtk_window_set_position(window: *mut Widget, position: c_int);
    pub(super) fn gtk_widget_set_can_default(widget: *mut Widget, value: c_int);
    pub(super) fn gtk_widget_grab_default(widget: *mut Widget);
    pub(super) fn gtk_label_set_mnemonic_widget(label: *mut Widget, widget: *mut Widget);
    pub(super) fn gtk_window_set_destroy_with_parent(window: *mut Widget, setting: c_int);
    pub(super) fn gtk_window_set_modal(window: *mut Widget, modal: c_int);
    pub(super) fn gtk_window_set_transient_for(window: *mut Widget, parent: *mut Widget);
    pub(super) fn gtk_window_get_transient_for(window: *mut Widget) -> *mut Widget;
    pub(super) fn gtk_entry_set_activates_default(entry: *mut Widget, setting: c_int);
    pub(super) fn gtk_entry_set_input_purpose(entry: *mut Widget, purpose: c_int);
    pub(super) fn gtk_label_set_markup(label: *mut Widget, markup: *const c_char);
    pub(super) fn gtk_label_set_line_wrap(label: *mut Widget, wrap: c_int);
    pub(super) fn gtk_label_set_selectable(label: *mut Widget, selectable: c_int);
    pub(super) fn gtk_label_set_line_wrap_mode(label: *mut Widget, mode: c_int);
    fn gtk_button_get_label(widget: *mut Widget) -> *const c_char;
    pub(super) fn gtk_button_set_label(widget: *mut Widget, text: *const c_char);
    pub(super) fn gtk_box_reorder_child(parent: *mut Widget, child: *mut Widget, position: c_int);
    pub(super) fn gtk_label_set_width_chars(label: *mut Widget, width: c_int);
    pub(super) fn gtk_label_set_max_width_chars(label: *mut Widget, width: c_int);
    pub(super) fn gtk_notebook_set_show_tabs(notebook: *mut Widget, show: c_int);
    pub(super) fn gtk_notebook_reorder_child(
        notebook: *mut Widget,
        child: *mut Widget,
        position: c_int,
    );
    pub(super) fn gtk_notebook_set_show_border(notebook: *mut Widget, show: c_int);
    pub(super) fn gtk_overlay_set_overlay_pass_through(
        overlay: *mut Widget,
        widget: *mut Widget,
        enabled: c_int,
    );
    pub(super) fn gtk_entry_progress_pulse(entry: *mut Widget);
    pub(super) fn gtk_entry_set_progress_fraction(entry: *mut Widget, fraction: c_double);
    pub(super) fn gtk_entry_set_progress_pulse_step(entry: *mut Widget, fraction: c_double);
    pub(super) fn gtk_cell_layout_clear(layout: *mut Widget);
    pub(super) fn gtk_cell_renderer_text_new() -> *mut Widget;
    pub(super) fn gtk_cell_layout_pack_start(layout: *mut Widget, cell: *mut Widget, expand: c_int);
    pub(super) fn gtk_cell_layout_add_attribute(
        layout: *mut Widget,
        cell: *mut Widget,
        attribute: *const c_char,
        column: c_int,
    );
    #[cfg(test)]
    pub(super) fn gtk_tree_model_get_iter_first(model: *mut Widget, iter: *mut TreeIter) -> c_int;
    pub(super) fn gtk_entry_completion_new() -> *mut Widget;
    pub(super) fn gtk_entry_set_completion(entry: *mut Widget, completion: *mut Widget);
    pub(super) fn gtk_entry_completion_set_model(completion: *mut Widget, model: *mut Widget);
    pub(super) fn gtk_entry_completion_get_model(completion: *mut Widget) -> *mut Widget;
    pub(super) fn gtk_entry_completion_set_text_column(completion: *mut Widget, column: c_int);
    pub(super) fn gtk_entry_completion_set_minimum_key_length(
        completion: *mut Widget,
        length: c_int,
    );
    pub(super) fn gtk_entry_completion_set_match_func(
        completion: *mut Widget,
        function: extern "C" fn(*mut Widget, *const c_char, *const TreeIter, *mut c_void) -> c_int,
        data: *mut c_void,
        destroy: Option<extern "C" fn(*mut c_void)>,
    );
    pub(super) fn gtk_list_store_newv(columns: c_int, types: *const usize) -> *mut Widget;
    pub(super) fn gtk_list_store_clear(store: *mut Widget);
    pub(super) fn gtk_list_store_append(store: *mut Widget, iter: *mut TreeIter);
    pub(super) fn gtk_list_store_set(store: *mut Widget, iter: *mut TreeIter, ...);
    pub(super) fn gtk_tree_model_get(model: *mut Widget, iter: *const TreeIter, ...);
    pub(super) fn gtk_popover_get_relative_to(popover: *mut Widget) -> *mut Widget;
    pub(super) fn gtk_gesture_drag_new(widget: *mut Widget) -> *mut Widget;
    pub(super) fn gtk_gesture_set_state(gesture: *mut Widget, state: c_int) -> c_int;
    pub(super) fn gtk_event_controller_get_widget(controller: *mut Widget) -> *mut Widget;
    pub(super) fn gtk_gesture_multi_press_new(widget: *mut Widget) -> *mut Widget;
    pub(super) fn gtk_gesture_single_set_button(gesture: *mut Widget, button: c_uint);
    pub(super) fn gtk_gesture_single_get_current_sequence(gesture: *mut Widget) -> *mut c_void;
    pub(super) fn gtk_gesture_get_last_event(
        gesture: *mut Widget,
        sequence: *mut c_void,
    ) -> *const GdkEvent;
    pub(super) fn gtk_event_controller_set_propagation_phase(gesture: *mut Widget, phase: c_int);
    pub(super) fn gtk_get_event_widget(event: *const GdkEvent) -> *mut Widget;
    pub(super) fn gtk_popover_new(relative_to: *mut Widget) -> *mut Widget;
    pub(super) fn gtk_file_chooser_native_new(
        title: *const c_char,
        parent: *mut Widget,
        action: c_int,
        accept: *const c_char,
        cancel: *const c_char,
    ) -> *mut Widget;
    pub(super) fn gtk_file_chooser_set_current_name(chooser: *mut Widget, name: *const c_char);
    pub(super) fn gtk_file_chooser_set_do_overwrite_confirmation(
        chooser: *mut Widget,
        confirm: c_int,
    );
    pub(super) fn gtk_file_chooser_get_file(chooser: *mut Widget) -> *mut Widget;
    pub(super) fn gtk_file_chooser_get_files(chooser: *mut Widget) -> *mut SList;
    pub(super) fn gtk_file_chooser_set_select_multiple(chooser: *mut Widget, multiple: c_int);
    pub(super) fn gtk_file_chooser_set_local_only(chooser: *mut Widget, local: c_int);
    pub(super) fn gtk_file_chooser_add_filter(chooser: *mut Widget, filter: *mut Widget);
    pub(super) fn gtk_file_filter_new() -> *mut Widget;
    pub(super) fn gtk_file_filter_set_name(filter: *mut Widget, name: *const c_char);
    pub(super) fn gtk_file_filter_add_pattern(filter: *mut Widget, pattern: *const c_char);
    pub(super) fn gtk_file_filter_add_mime_type(filter: *mut Widget, mime: *const c_char);
    pub(super) fn gtk_file_chooser_set_current_folder_file(
        chooser: *mut Widget,
        file: *mut Widget,
        error: *mut *mut c_void,
    ) -> c_int;
    pub(super) fn gtk_native_dialog_run(dialog: *mut Widget) -> c_int;
    pub(super) fn gtk_native_dialog_show(dialog: *mut Widget);
    pub(super) fn gtk_native_dialog_destroy(dialog: *mut Widget);
    pub(super) fn gtk_popover_popup(popover: *mut Widget);
    pub(super) fn gtk_widget_get_visible(widget: *mut Widget) -> c_int;
    pub(super) fn gtk_widget_add_tick_callback(
        widget: *mut Widget,
        callback: extern "C" fn(*mut Widget, *mut c_void, *mut c_void) -> c_int,
        data: *mut c_void,
        notify: Option<extern "C" fn(*mut c_void)>,
    ) -> c_uint;
    pub(super) fn gtk_widget_get_scale_factor(widget: *mut Widget) -> c_int;
    pub(super) fn gtk_widget_get_mapped(widget: *mut Widget) -> c_int;
    pub(super) fn gtk_widget_is_ancestor(widget: *mut Widget, ancestor: *mut Widget) -> c_int;
    pub(super) fn gtk_window_get_focus(window: *mut Widget) -> *mut Widget;
    pub(super) fn gtk_list_box_new() -> *mut Widget;
    pub(super) fn gtk_list_box_row_new() -> *mut Widget;
    pub(super) fn gtk_list_box_row_set_selectable(row: *mut Widget, selectable: c_int);
    pub(super) fn gtk_list_box_row_set_activatable(row: *mut Widget, activatable: c_int);
    pub(super) fn gtk_list_box_insert(list: *mut Widget, child: *mut Widget, position: c_int);
    pub(super) fn gtk_list_box_select_row(list: *mut Widget, row: *mut Widget);
    pub(super) fn gtk_list_box_get_selected_row(list: *mut Widget) -> *mut Widget;
    pub(super) fn gtk_list_box_get_selected_rows(list: *mut Widget) -> *mut GList;
    pub(super) fn gtk_list_box_set_selection_mode(list: *mut Widget, mode: c_int);
    pub(super) fn gtk_popover_popdown(popover: *mut Widget);
    pub(super) fn gtk_popover_set_pointing_to(popover: *mut Widget, rect: *const GdkRectangle);
    pub(super) fn gtk_clipboard_get_for_display(
        display: *mut Widget,
        selection: *mut c_void,
    ) -> *mut Widget;
    pub(super) fn gtk_clipboard_wait_for_text(clipboard: *mut Widget) -> *mut c_char;
    pub(super) fn gtk_clipboard_set_text(clipboard: *mut Widget, text: *const c_char, len: c_int);
    pub(super) fn gtk_clipboard_set_image(clipboard: *mut Widget, pixbuf: *mut c_void);
    pub(super) fn gtk_drag_source_set(
        widget: *mut Widget,
        button_mask: c_uint,
        targets: *const c_void,
        count: c_int,
        actions: c_uint,
    );
    pub(super) fn gtk_drag_source_add_uri_targets(widget: *mut Widget);
    pub(super) fn gtk_drag_dest_set(
        widget: *mut Widget,
        flags: c_uint,
        targets: *const c_void,
        count: c_int,
        actions: c_uint,
    );
    pub(super) fn gtk_drag_dest_add_uri_targets(widget: *mut Widget);
    pub(super) fn gtk_target_list_new(targets: *const c_void, count: c_uint) -> *mut c_void;
    pub(super) fn gtk_target_list_add_uri_targets(targets: *mut c_void, info: c_uint);
    pub(super) fn gtk_target_list_unref(targets: *mut c_void);
    pub(super) fn gtk_drag_begin_with_coordinates(
        widget: *mut Widget,
        targets: *mut c_void,
        actions: c_uint,
        button: c_int,
        event: *const GdkEvent,
        x: c_int,
        y: c_int,
    ) -> *mut c_void;
    pub(super) fn gtk_drag_finish(
        context: *mut c_void,
        success: c_int,
        delete: c_int,
        time: c_uint,
    );
    pub(super) fn gtk_drag_get_source_widget(context: *mut c_void) -> *mut Widget;
    pub(super) fn gtk_selection_data_get_target(selection: *const c_void) -> *mut c_void;
    pub(super) fn gtk_selection_data_set(
        selection: *mut c_void,
        target: *mut c_void,
        format: c_int,
        bytes: *const u8,
        length: c_int,
    );
    pub(super) fn gtk_selection_data_get_uris(selection: *mut c_void) -> *mut *mut c_char;
    pub(super) fn gtk_selection_data_set_uris(
        selection: *mut c_void,
        uris: *mut *mut c_char,
    ) -> c_int;
    pub(super) fn gtk_clipboard_store(clipboard: *mut Widget);
    pub(super) fn gtk_popover_set_modal(popover: *mut Widget, modal: c_int);
    pub(super) fn gtk_popover_set_relative_to(popover: *mut Widget, relative_to: *mut Widget);
    pub(super) fn gtk_popover_set_position(popover: *mut Widget, position: c_int);
    pub(super) fn gtk_scrolled_window_set_min_content_height(window: *mut Widget, height: c_int);
    pub(super) fn gtk_scrolled_window_set_max_content_height(window: *mut Widget, height: c_int);
    pub(super) fn gtk_scrolled_window_set_propagate_natural_height(
        window: *mut Widget,
        propagate: c_int,
    );
    pub(super) fn gtk_scrolled_window_get_vadjustment(window: *mut Widget) -> *mut Adjustment;
    pub(super) fn gtk_separator_new(orientation: c_int) -> *mut Widget;
    pub(super) fn gtk_stack_new() -> *mut Widget;
    pub(super) fn gtk_stack_set_homogeneous(stack: *mut Widget, homogeneous: c_int);
    pub(super) fn gtk_stack_add_named(stack: *mut Widget, child: *mut Widget, name: *const c_char);
    pub(super) fn gtk_stack_set_visible_child_name(stack: *mut Widget, name: *const c_char);
    pub(super) fn gtk_main();
    pub(super) fn gtk_main_quit();
    pub(super) fn gtk_window_new(kind: c_int) -> *mut Widget;
    pub(super) fn gtk_window_close(window: *mut Widget);
    pub(super) fn gtk_window_get_size(window: *mut Widget, width: *mut c_int, height: *mut c_int);
    pub(super) fn gtk_window_present(window: *mut Widget);
    pub(super) fn gtk_window_set_titlebar(window: *mut Widget, titlebar: *mut Widget);
    pub(super) fn gtk_header_bar_new() -> *mut Widget;
    pub(super) fn gtk_header_bar_set_custom_title(header: *mut Widget, title: *mut Widget);
    pub(super) fn gtk_header_bar_set_has_subtitle(header: *mut Widget, value: c_int);
    pub(super) fn gtk_header_bar_set_show_close_button(header: *mut Widget, value: c_int);
    #[cfg(windows)]
    pub(super) fn gtk_header_bar_set_decoration_layout(header: *mut Widget, layout: *const c_char);
    pub(super) fn gtk_widget_set_hexpand(widget: *mut Widget, expand: c_int);
    pub(super) fn gtk_window_set_default_size(window: *mut Widget, width: c_int, height: c_int);
    pub(super) fn gtk_window_set_title(window: *mut Widget, title: *const c_char);
    pub(super) fn gtk_window_fullscreen(window: *mut Widget);
    pub(super) fn gtk_window_unfullscreen(window: *mut Widget);
    pub(super) fn gtk_window_set_default_icon(icon: *mut c_void);
    pub(super) fn gtk_container_add(container: *mut Widget, child: *mut Widget);
    pub(super) fn gtk_container_remove(container: *mut Widget, child: *mut Widget);
    pub(super) fn gtk_bin_get_child(bin: *mut Widget) -> *mut Widget;
    pub(super) fn gtk_paned_new(orientation: c_int) -> *mut Widget;
    pub(super) fn gtk_paned_pack1(
        paned: *mut Widget,
        child: *mut Widget,
        resize: c_int,
        shrink: c_int,
    );
    pub(super) fn gtk_paned_pack2(
        paned: *mut Widget,
        child: *mut Widget,
        resize: c_int,
        shrink: c_int,
    );
    pub(super) fn gtk_paned_set_wide_handle(paned: *mut Widget, wide: c_int);
    pub(super) fn gtk_paned_set_position(paned: *mut Widget, position: c_int);
    pub(super) fn gtk_box_new(orientation: c_int, spacing: c_int) -> *mut Widget;
    pub(super) fn gtk_orientable_set_orientation(widget: *mut Widget, orientation: c_int);
    pub(super) fn gtk_box_set_center_widget(container: *mut Widget, child: *mut Widget);
    pub(super) fn gtk_entry_set_max_width_chars(entry: *mut Widget, width: c_int);
    pub(super) fn gtk_entry_set_alignment(entry: *mut Widget, alignment: f32);
    pub(super) fn gtk_box_pack_start(
        container: *mut Widget,
        child: *mut Widget,
        expand: c_int,
        fill: c_int,
        padding: c_uint,
    );
    pub(super) fn gtk_button_new_with_label(label: *const c_char) -> *mut Widget;
    pub(super) fn gtk_im_multicontext_new() -> *mut Widget;
    pub(super) fn gtk_im_context_set_client_window(context: *mut Widget, window: *mut GdkWindow);
    pub(super) fn gtk_im_context_focus_in(context: *mut Widget);
    pub(super) fn gtk_im_context_focus_out(context: *mut Widget);
    pub(super) fn gtk_im_context_set_use_preedit(context: *mut Widget, enabled: c_int);
    pub(super) fn gtk_im_context_set_cursor_location(
        context: *mut Widget,
        rect: *const GdkRectangle,
    );
    pub(super) fn gtk_im_context_filter_keypress(
        context: *mut Widget,
        event: *const GdkEvent,
    ) -> c_int;
    pub(super) fn gtk_entry_new() -> *mut Widget;
    pub(super) fn gtk_entry_set_placeholder_text(entry: *mut Widget, text: *const c_char);
    pub(super) fn gtk_entry_set_text(entry: *mut Widget, text: *const c_char);
    pub(super) fn gtk_label_get_text(label: *mut Widget) -> *const c_char;
    pub(super) fn gtk_entry_get_text(entry: *mut Widget) -> *const c_char;
    pub(super) fn gtk_entry_set_visibility(entry: *mut Widget, visible: c_int);
    pub(super) fn gtk_list_box_get_row_at_index(list: *mut Widget, index: c_int) -> *mut Widget;
    pub(super) fn gtk_list_box_set_adjustment(list: *mut Widget, adjustment: *mut Adjustment);
    pub(super) fn gtk_list_box_row_get_index(row: *mut Widget) -> c_int;
    pub(super) fn gtk_widget_get_toplevel(widget: *mut Widget) -> *mut Widget;
    pub(super) fn gtk_widget_translate_coordinates(
        widget: *mut Widget,
        dest: *mut Widget,
        x: c_int,
        y: c_int,
        dest_x: *mut c_int,
        dest_y: *mut c_int,
    ) -> c_int;
    pub(super) fn gtk_entry_set_attributes(entry: *mut Widget, attributes: *mut c_void);
    pub(super) fn gtk_entry_set_width_chars(entry: *mut Widget, width: c_int);
    pub(super) fn gtk_entry_set_max_length(entry: *mut Widget, length: c_int);
    pub(super) fn gtk_editable_select_region(editable: *mut Widget, start: c_int, end: c_int);
    pub(super) fn gtk_text_view_set_monospace(view: *mut Widget, monospace: c_int);
    pub(super) fn gtk_text_view_new() -> *mut Widget;
    pub(super) fn gtk_text_view_get_buffer(view: *mut Widget) -> *mut Widget;
    pub(super) fn gtk_combo_box_text_new() -> *mut Widget;
    pub(super) fn gtk_combo_box_text_append_text(combo: *mut Widget, text: *const c_char);
    pub(super) fn gtk_combo_box_text_remove_all(combo: *mut Widget);
    pub(super) fn gtk_combo_box_get_active(combo: *mut Widget) -> c_int;
    pub(super) fn gtk_combo_box_set_active(combo: *mut Widget, index: c_int);
    pub(super) fn gtk_text_view_set_editable(view: *mut Widget, editable: c_int);
    pub(super) fn gtk_text_view_set_cursor_visible(view: *mut Widget, visible: c_int);
    pub(super) fn gtk_text_view_set_left_margin(view: *mut Widget, margin: c_int);
    pub(super) fn gtk_text_view_set_right_margin(view: *mut Widget, margin: c_int);
    pub(super) fn gtk_text_view_set_wrap_mode(view: *mut Widget, mode: c_int);
    pub(super) fn gtk_text_buffer_set_text(buffer: *mut Widget, text: *const c_char, len: c_int);
    pub(super) fn gtk_text_view_im_context_filter_keypress(
        view: *mut Widget,
        event: *const GdkEvent,
    ) -> c_int;
    pub(super) fn gtk_overlay_new() -> *mut Widget;
    pub(super) fn gtk_overlay_add_overlay(overlay: *mut Widget, widget: *mut Widget);
    pub(super) fn gtk_spinner_new() -> *mut Widget;
    pub(super) fn gtk_spinner_start(spinner: *mut Widget);
    pub(super) fn gtk_label_new(text: *const c_char) -> *mut Widget;
    pub(super) fn gtk_label_set_text(label: *mut Widget, text: *const c_char);
    pub(super) fn gtk_label_set_ellipsize(label: *mut Widget, mode: c_int);
    pub(super) fn gtk_label_set_xalign(label: *mut Widget, align: f32);
    pub(super) fn gtk_notebook_new() -> *mut Widget;
    pub(super) fn gtk_notebook_append_page(
        notebook: *mut Widget,
        child: *mut Widget,
        label: *mut Widget,
    ) -> c_int;
    pub(super) fn gtk_notebook_get_current_page(notebook: *mut Widget) -> c_int;
    pub(super) fn gtk_notebook_set_current_page(notebook: *mut Widget, page: c_int);
    pub(super) fn gtk_notebook_remove_page(notebook: *mut Widget, page: c_int);
    pub(super) fn gtk_scrolled_window_new(
        horizontal: *mut Adjustment,
        vertical: *mut Adjustment,
    ) -> *mut Widget;
    pub(super) fn gtk_scrolled_window_set_policy(
        window: *mut Widget,
        horizontal: c_int,
        vertical: c_int,
    );
    pub(super) fn gtk_scrollbar_new(orientation: c_int, adjustment: *mut Adjustment)
    -> *mut Widget;
    pub(super) fn gtk_range_get_adjustment(range: *mut Widget) -> *mut Adjustment;
    pub(super) fn gtk_adjustment_configure(
        adjustment: *mut Adjustment,
        value: c_double,
        lower: c_double,
        upper: c_double,
        step_increment: c_double,
        page_increment: c_double,
        page_size: c_double,
    );
    pub(super) fn gtk_adjustment_get_value(adjustment: *mut Adjustment) -> c_double;
    pub(super) fn gtk_adjustment_get_upper(adjustment: *mut Adjustment) -> c_double;
    pub(super) fn gtk_adjustment_get_page_size(adjustment: *mut Adjustment) -> c_double;
    pub(super) fn gtk_adjustment_clamp_page(
        adjustment: *mut Adjustment,
        lower: c_double,
        upper: c_double,
    );
    pub(super) fn gtk_adjustment_set_value(adjustment: *mut Adjustment, value: c_double);
    pub(super) fn gtk_drawing_area_new() -> *mut Widget;
    pub(super) fn gtk_widget_set_has_window(widget: *mut Widget, has_window: c_int);
    pub(super) fn gtk_widget_set_can_focus(widget: *mut Widget, can_focus: c_int);
    pub(super) fn gtk_widget_show_all(widget: *mut Widget);
    pub(super) fn gtk_widget_destroy(widget: *mut Widget);
    pub(super) fn gtk_widget_queue_draw(widget: *mut Widget);
    pub(super) fn gtk_widget_queue_draw_area(
        widget: *mut Widget,
        x: c_int,
        y: c_int,
        width: c_int,
        height: c_int,
    );
    pub(super) fn gtk_widget_set_sensitive(widget: *mut Widget, sensitive: c_int);
    pub(super) fn gtk_widget_grab_focus(widget: *mut Widget);
    pub(super) fn gtk_widget_has_focus(widget: *mut Widget) -> c_int;
    pub(super) fn gtk_image_new() -> *mut Widget;
    pub(super) fn gtk_image_set_from_pixbuf(image: *mut Widget, pixbuf: *mut c_void);
    pub(super) fn gtk_widget_set_tooltip_text(widget: *mut Widget, text: *const c_char);
    pub(super) fn gtk_widget_add_events(widget: *mut Widget, mask: c_int);
    pub(super) fn gtk_event_box_new() -> *mut Widget;
    pub(super) fn gtk_widget_get_window(widget: *mut Widget) -> *mut GdkWindow;
    pub(super) fn gtk_widget_get_display(widget: *mut Widget) -> *mut Widget;
    pub(super) fn gtk_widget_set_size_request(widget: *mut Widget, width: c_int, height: c_int);

    pub(super) fn gtk_editable_set_position(editable: *mut Widget, position: c_int);
    pub(super) fn gtk_widget_set_halign(widget: *mut Widget, align: c_int);
    pub(super) fn gtk_widget_set_valign(widget: *mut Widget, align: c_int);
    pub(super) fn gtk_widget_set_margin_start(widget: *mut Widget, margin: c_int);
    pub(super) fn gtk_widget_set_margin_end(widget: *mut Widget, margin: c_int);
    pub(super) fn gtk_widget_set_margin_top(widget: *mut Widget, margin: c_int);
    pub(super) fn gtk_widget_set_margin_bottom(widget: *mut Widget, margin: c_int);
    pub(super) fn gtk_widget_get_allocated_width(widget: *mut Widget) -> c_int;
    pub(super) fn gtk_widget_get_allocated_height(widget: *mut Widget) -> c_int;
}

#[cfg_attr(
    not(windows),
    link(name = "libatk-1.0.so.0", kind = "dylib", modifiers = "+verbatim")
)]
#[cfg_attr(windows, link(name = "libatk-1.0-0", kind = "raw-dylib"))]
unsafe extern "C" {
    pub(super) fn atk_object_set_name(object: *mut Widget, name: *const c_char);
}

#[cfg_attr(
    not(windows),
    link(name = "libgdk-3.so.0", kind = "dylib", modifiers = "+verbatim")
)]
#[cfg_attr(windows, link(name = "libgdk-3-0", kind = "raw-dylib"))]
unsafe extern "C" {
    pub(super) fn gdk_frame_clock_get_refresh_info(
        clock: *mut c_void,
        base_time: i64,
        interval: *mut i64,
        presentation: *mut i64,
    );
    #[cfg(target_os = "linux")]
    pub(super) fn gdk_display_get_name(display: *mut Widget) -> *const c_char;
    #[cfg(target_os = "linux")]
    pub(super) fn gdk_display_get_n_monitors(display: *mut Widget) -> c_int;
    #[cfg(target_os = "linux")]
    pub(super) fn gdk_display_get_monitor(display: *mut Widget, index: c_int) -> *mut Widget;
    #[cfg(target_os = "linux")]
    pub(super) fn gdk_monitor_get_geometry(monitor: *mut Widget, rect: *mut GdkRectangle);
    #[cfg(target_os = "linux")]
    pub(super) fn gdk_monitor_get_scale_factor(monitor: *mut Widget) -> c_int;
    pub(super) fn gdk_screen_get_default() -> *mut Widget;
    pub(super) fn gdk_event_get_button(event: *const GdkEvent, button: *mut c_uint) -> c_int;
    pub(super) fn gdk_event_get_click_count(event: *const GdkEvent, count: *mut c_uint) -> c_int;
    #[cfg(windows)]
    pub(super) fn gdk_win32_window_get_handle(
        window: *mut GdkWindow,
    ) -> windows_sys::Win32::Foundation::HWND;
    pub(super) fn gdk_atom_intern_static_string(name: *const c_char) -> *mut c_void;
    pub(super) fn gdk_event_get_scroll_direction(
        event: *const GdkEvent,
        direction: *mut c_int,
    ) -> c_int;
    pub(super) fn gdk_event_get_scroll_deltas(
        event: *const GdkEvent,
        dx: *mut c_double,
        dy: *mut c_double,
    ) -> c_int;
    pub(super) fn gdk_display_get_default_seat(display: *mut Widget) -> *mut Widget;
    pub(super) fn gdk_seat_get_pointer(seat: *mut Widget) -> *mut Widget;
    pub(super) fn gdk_window_get_device_position(
        window: *mut GdkWindow,
        device: *mut Widget,
        x: *mut c_int,
        y: *mut c_int,
        mask: *mut c_uint,
    ) -> *mut GdkWindow;
    pub(super) fn gdk_event_get_root_coords(
        event: *const GdkEvent,
        x: *mut c_double,
        y: *mut c_double,
    ) -> c_int;
    pub(super) fn gdk_event_get_coords(
        event: *const GdkEvent,
        x: *mut c_double,
        y: *mut c_double,
    ) -> c_int;
    pub(super) fn gdk_keyval_to_unicode(value: c_uint) -> c_uint;
    pub(super) fn gdk_event_get_keyval(event: *const GdkEvent, keyval: *mut c_uint) -> c_int;
    pub(super) fn gdk_event_get_state(event: *const GdkEvent, state: *mut c_uint) -> c_int;
    pub(super) fn gdk_window_set_cursor(window: *mut GdkWindow, cursor: *mut GdkCursor);
    pub(super) fn gdk_cursor_new_from_name(
        display: *mut Widget,
        name: *const c_char,
    ) -> *mut GdkCursor;
}

#[cfg_attr(
    not(windows),
    link(name = "libgobject-2.0.so.0", kind = "dylib", modifiers = "+verbatim")
)]
#[cfg_attr(windows, link(name = "libgobject-2.0-0", kind = "raw-dylib"))]
unsafe extern "C" {
    pub(super) fn g_type_from_name(name: *const c_char) -> usize;
    pub(super) fn g_object_set_data_full(
        object: *mut Widget,
        key: *const c_char,
        data: *mut c_void,
        destroy: Option<unsafe extern "C" fn(*mut c_void)>,
    );
    pub(super) fn g_object_get_data(object: *mut Widget, key: *const c_char) -> *mut c_void;
    pub(super) fn g_object_ref(object: *mut c_void) -> *mut c_void;
    pub(super) fn g_object_unref(object: *mut c_void);
    pub(super) fn g_signal_emit_by_name(instance: *mut Widget, signal: *const c_char, ...);
    pub(super) fn g_object_get(object: *mut Widget, property: *const c_char, ...);
    pub(super) fn g_object_set(object: *mut Widget, property: *const c_char, ...);
    pub(super) fn g_signal_connect_data(
        instance: *mut Widget,
        detailed_signal: *const c_char,
        handler: *const c_void,
        data: *mut c_void,
        destroy: Option<unsafe extern "C" fn(*mut c_void, *mut c_void)>,
        flags: c_uint,
    ) -> c_ulong;
}

#[cfg_attr(
    not(windows),
    link(name = "libglib-2.0.so.0", kind = "dylib", modifiers = "+verbatim")
)]
#[cfg_attr(windows, link(name = "libglib-2.0-0", kind = "raw-dylib"))]
unsafe extern "C" {
    pub(super) fn g_main_loop_new(context: *mut c_void, running: c_int) -> *mut c_void;
    pub(super) fn g_main_loop_run(event_loop: *mut c_void);
    pub(super) fn g_main_loop_quit(event_loop: *mut c_void);
    pub(super) fn g_main_loop_unref(event_loop: *mut c_void);
    pub(super) fn g_bytes_new(data: *const u8, size: usize) -> *mut c_void;
    pub(super) fn g_bytes_unref(bytes: *mut c_void);
    pub(super) fn g_set_application_name(application_name: *const c_char);
    pub(super) fn g_free(data: *mut c_void);
    pub(super) fn g_slist_free(list: *mut SList);
    pub(super) fn g_list_free(list: *mut GList);
    pub(super) fn g_strfreev(strings: *mut *mut c_char);
    pub(super) fn g_get_user_special_dir(directory: c_int) -> *const c_char;
    pub(super) fn g_idle_add(
        callback: extern "C" fn(*mut c_void) -> c_int,
        data: *mut c_void,
    ) -> c_uint;
    pub(super) fn g_get_monotonic_time() -> i64;
    pub(super) fn g_timeout_add(
        milliseconds: c_uint,
        callback: extern "C" fn(*mut c_void) -> c_int,
        data: *mut c_void,
    ) -> c_uint;
    pub(super) fn g_source_remove(id: c_uint) -> c_int;
    pub(super) fn g_main_context_find_source_by_id(context: *mut c_void, id: c_uint)
    -> *mut c_void;
}

#[cfg_attr(
    not(windows),
    link(name = "libgio-2.0.so.0", kind = "dylib", modifiers = "+verbatim")
)]
#[cfg_attr(windows, link(name = "libgio-2.0-0", kind = "raw-dylib"))]
unsafe extern "C" {
    #[cfg(target_os = "linux")]
    pub(super) fn g_cancellable_new() -> *mut c_void;
    #[cfg(target_os = "linux")]
    pub(super) fn g_cancellable_cancel(cancellable: *mut c_void);
    #[cfg(target_os = "linux")]
    pub(super) fn g_error_free(error: *mut c_void);
    pub(super) fn g_memory_input_stream_new_from_data(
        data: *const u8,
        len: isize,
        destroy: Option<unsafe extern "C" fn(*mut c_void)>,
    ) -> *mut c_void;
    #[cfg(target_os = "linux")]
    pub(super) fn g_app_launch_context_new() -> *mut c_void;
    #[cfg(target_os = "linux")]
    pub(super) fn g_app_launch_context_unsetenv(context: *mut c_void, variable: *const c_char);
    pub(super) fn g_app_info_launch_default_for_uri(
        uri: *const c_char,
        context: *mut c_void,
        error: *mut *mut c_void,
    ) -> c_int;
    pub(super) fn g_file_get_path(file: *mut Widget) -> *mut c_char;
    pub(super) fn g_file_new_for_path(path: *const c_char) -> *mut Widget;
}

#[cfg_attr(
    not(windows),
    link(
        name = "libgdk_pixbuf-2.0.so.0",
        kind = "dylib",
        modifiers = "+verbatim"
    )
)]
#[cfg_attr(windows, link(name = "libgdk_pixbuf-2.0-0", kind = "raw-dylib"))]
unsafe extern "C" {
    pub(super) fn gdk_pixbuf_new_from_bytes(
        bytes: *mut c_void,
        colorspace: c_int,
        has_alpha: c_int,
        bits_per_sample: c_int,
        width: c_int,
        height: c_int,
        rowstride: c_int,
    ) -> *mut c_void;
    pub(super) fn gdk_pixbuf_new_from_stream(
        stream: *mut c_void,
        cancellable: *mut c_void,
        error: *mut *mut c_void,
    ) -> *mut c_void;
}

// Use control captions only. Entry contents can contain passwords or API keys.
pub(super) unsafe fn action_button(label: &CStr) -> *mut Widget {
    unsafe {
        let button = gtk_button_new_with_label(label.as_ptr());
        gtk_widget_set_tooltip_text(button, label.as_ptr());
        button
    }
}

pub(super) unsafe fn check_button(label: &CStr) -> *mut Widget {
    unsafe {
        let button = gtk_check_button_new_with_label(label.as_ptr());
        gtk_widget_set_tooltip_text(button, label.as_ptr());
        button
    }
}

pub(super) unsafe fn set_action_label(button: *mut Widget, label: *const c_char) {
    unsafe {
        let current = gtk_button_get_label(button);
        if !current.is_null() && CStr::from_ptr(current) == CStr::from_ptr(label) {
            return;
        }
        gtk_button_set_label(button, label);
        gtk_widget_set_tooltip_text(button, label);
    }
}

pub(super) unsafe fn entry_hint(entry: *mut Widget, label: &CStr) {
    unsafe {
        gtk_entry_set_placeholder_text(entry, label.as_ptr());
        gtk_widget_set_tooltip_text(entry, label.as_ptr());
    }
}
