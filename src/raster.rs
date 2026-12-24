//! Cairo surface output and Pango text shaping for the Rust layout engine.

mod background;
mod border;

use std::{
    ffi::{CStr, CString, c_char, c_double, c_int, c_uint, c_void},
    fs::File,
    io::Write,
    ops::Range,
    path::Path,
    ptr::NonNull,
    sync::Arc,
};

use crate::layout::borders::corner_radii;
use crate::{
    css::{Color, Font},
    layout::{BoxPaint, Fragment, FragmentKind, LayoutPage, Rect, TextMeasurer, TextMetrics},
};

const ARGB32: c_int = 0;
const A8: c_int = 2;

#[repr(C)]
struct CairoSurface {
    _opaque: [u8; 0],
}
#[repr(C)]
struct CairoContext {
    _opaque: [u8; 0],
}
#[repr(C)]
struct PangoLayout {
    _opaque: [u8; 0],
}
#[repr(C)]
struct PangoLayoutLine {
    _opaque: [u8; 0],
}
#[repr(C)]
struct PangoFontDescription {
    _opaque: [u8; 0],
}

#[cfg_attr(
    not(windows),
    link(name = "libcairo.so.2", kind = "dylib", modifiers = "+verbatim")
)]
#[cfg_attr(windows, link(name = "libcairo-2", kind = "raw-dylib"))]
unsafe extern "C" {
    fn cairo_image_surface_create(format: c_int, width: c_int, height: c_int) -> *mut CairoSurface;
    fn cairo_image_surface_get_stride(surface: *mut CairoSurface) -> c_int;
    fn cairo_image_surface_get_width(surface: *mut CairoSurface) -> c_int;
    fn cairo_image_surface_get_height(surface: *mut CairoSurface) -> c_int;
    fn cairo_surface_mark_dirty(surface: *mut CairoSurface);
    fn cairo_get_group_target(context: *mut CairoContext) -> *mut CairoSurface;
    fn cairo_image_surface_get_data(surface: *mut CairoSurface) -> *mut u8;
    fn cairo_surface_flush(surface: *mut CairoSurface);
    fn cairo_image_surface_create_for_data(
        data: *mut u8,
        format: c_int,
        width: c_int,
        height: c_int,
        stride: c_int,
    ) -> *mut CairoSurface;
    fn cairo_set_source_surface(
        context: *mut CairoContext,
        surface: *mut CairoSurface,
        x: c_double,
        y: c_double,
    );
    fn cairo_get_source(context: *mut CairoContext) -> *mut c_void;
    fn cairo_pattern_set_extend(pattern: *mut c_void, extend: c_int);
    fn cairo_translate(context: *mut CairoContext, x: c_double, y: c_double);
    fn cairo_scale(context: *mut CairoContext, x: c_double, y: c_double);
    fn cairo_surface_destroy(surface: *mut CairoSurface);
    fn cairo_surface_status(surface: *mut CairoSurface) -> c_int;
    fn cairo_surface_write_to_png_stream(
        surface: *mut CairoSurface,
        write: unsafe extern "C" fn(*mut c_void, *const u8, c_uint) -> c_int,
        closure: *mut c_void,
    ) -> c_int;
    fn cairo_status_to_string(status: c_int) -> *const c_char;
    fn cairo_create(surface: *mut CairoSurface) -> *mut CairoContext;
    fn cairo_reference(context: *mut CairoContext) -> *mut CairoContext;
    fn cairo_clip_extents(
        context: *mut CairoContext,
        x1: *mut f64,
        y1: *mut f64,
        x2: *mut f64,
        y2: *mut f64,
    );
    fn cairo_destroy(context: *mut CairoContext);
    fn cairo_status(context: *mut CairoContext) -> c_int;
    fn cairo_save(context: *mut CairoContext);
    fn cairo_restore(context: *mut CairoContext);
    fn cairo_set_source_rgba(
        context: *mut CairoContext,
        r: c_double,
        g: c_double,
        b: c_double,
        a: c_double,
    );
    fn cairo_paint(context: *mut CairoContext);
    fn cairo_rectangle(
        context: *mut CairoContext,
        x: c_double,
        y: c_double,
        w: c_double,
        h: c_double,
    );
    fn cairo_pdf_surface_create_for_stream(
        write: unsafe extern "C" fn(*mut c_void, *const u8, c_uint) -> c_int,
        closure: *mut c_void,
        width: c_double,
        height: c_double,
    ) -> *mut CairoSurface;
    fn cairo_show_page(context: *mut CairoContext);
    fn cairo_set_font_size(context: *mut CairoContext, size: f64);
    fn cairo_show_text(context: *mut CairoContext, text: *const std::ffi::c_char);
    fn cairo_surface_finish(surface: *mut CairoSurface);
    fn cairo_fill(context: *mut CairoContext);
    fn cairo_clip(context: *mut CairoContext);
    fn cairo_set_fill_rule(context: *mut CairoContext, fill_rule: c_int);
    fn cairo_move_to(context: *mut CairoContext, x: c_double, y: c_double);
    fn cairo_new_path(context: *mut CairoContext);
    fn cairo_line_to(context: *mut CairoContext, x: c_double, y: c_double);
    fn cairo_curve_to(
        context: *mut CairoContext,
        x1: c_double,
        y1: c_double,
        x2: c_double,
        y2: c_double,
        x3: c_double,
        y3: c_double,
    );
    fn cairo_close_path(context: *mut CairoContext);
    fn cairo_arc(
        context: *mut CairoContext,
        x: c_double,
        y: c_double,
        radius: c_double,
        start: c_double,
        end: c_double,
    );
    fn cairo_arc_negative(
        context: *mut CairoContext,
        x: c_double,
        y: c_double,
        radius: c_double,
        start: c_double,
        end: c_double,
    );
    fn cairo_set_operator(context: *mut CairoContext, operator: c_int);
    fn cairo_stroke(context: *mut CairoContext);
    fn cairo_set_line_width(context: *mut CairoContext, width: c_double);
    fn cairo_set_line_cap(context: *mut CairoContext, cap: c_int);
    fn cairo_set_line_join(context: *mut CairoContext, join: c_int);
    fn cairo_set_miter_limit(context: *mut CairoContext, limit: c_double);
    fn cairo_set_dash(
        context: *mut CairoContext,
        dashes: *const c_double,
        count: c_int,
        offset: c_double,
    );
    fn cairo_push_group(context: *mut CairoContext);
    fn cairo_pop_group_to_source(context: *mut CairoContext);
    fn cairo_mask(context: *mut CairoContext, pattern: *mut c_void);
    fn cairo_mask_surface(
        context: *mut CairoContext,
        mask: *mut CairoSurface,
        x: c_double,
        y: c_double,
    );
    fn cairo_paint_with_alpha(context: *mut CairoContext, alpha: c_double);
    fn cairo_set_source(context: *mut CairoContext, pattern: *mut c_void);
    fn cairo_pattern_create_for_surface(surface: *mut CairoSurface) -> *mut c_void;
    fn cairo_pattern_set_matrix(pattern: *mut c_void, matrix: *const Matrix);
    fn cairo_pattern_create_linear(
        x0: c_double,
        y0: c_double,
        x1: c_double,
        y1: c_double,
    ) -> *mut c_void;
    fn cairo_pattern_add_color_stop_rgba(
        pattern: *mut c_void,
        offset: c_double,
        r: c_double,
        g: c_double,
        b: c_double,
        a: c_double,
    );
    fn cairo_pattern_destroy(pattern: *mut c_void);
    fn cairo_transform(context: *mut CairoContext, matrix: *const Matrix);
}

#[repr(C)]
struct Matrix {
    xx: c_double,
    yx: c_double,
    xy: c_double,
    yy: c_double,
    x0: c_double,
    y0: c_double,
}

#[cfg_attr(
    not(windows),
    link(
        name = "libpangocairo-1.0.so.0",
        kind = "dylib",
        modifiers = "+verbatim"
    )
)]
#[cfg_attr(windows, link(name = "libpangocairo-1.0-0", kind = "raw-dylib"))]
unsafe extern "C" {
    fn pango_cairo_font_map_get_default() -> *mut c_void;
    #[cfg(target_os = "linux")]
    fn pango_cairo_font_map_set_default(map: *mut c_void);
    fn pango_cairo_create_layout(context: *mut CairoContext) -> *mut PangoLayout;
    fn pango_cairo_show_layout(context: *mut CairoContext, layout: *mut PangoLayout);
    fn pango_cairo_layout_path(context: *mut CairoContext, layout: *mut PangoLayout);
    fn pango_cairo_font_map_new_for_font_type(kind: c_int) -> *mut c_void;
    #[cfg(windows)]
    fn pango_cairo_update_context(cairo: *mut CairoContext, context: *mut c_void);
}

#[repr(C)]
#[derive(Default)]
struct PangoRectangle {
    x: c_int,
    y: c_int,
    width: c_int,
    height: c_int,
}

#[repr(C)]
struct PangoAttribute {
    klass: *const c_void,
    start_index: c_uint,
    end_index: c_uint,
}

#[cfg_attr(
    not(windows),
    link(name = "libpango-1.0.so.0", kind = "dylib", modifiers = "+verbatim")
)]
#[cfg_attr(windows, link(name = "libpango-1.0-0", kind = "raw-dylib"))]
unsafe extern "C" {
    fn pango_font_description_new() -> *mut PangoFontDescription;
    fn pango_font_description_free(description: *mut PangoFontDescription);
    fn pango_font_description_set_family(
        description: *mut PangoFontDescription,
        family: *const c_char,
    );
    fn pango_font_description_set_absolute_size(
        description: *mut PangoFontDescription,
        size: c_double,
    );
    fn pango_font_description_set_weight(description: *mut PangoFontDescription, weight: c_int);
    fn pango_font_description_set_style(description: *mut PangoFontDescription, style: c_int);
    fn pango_layout_set_font_description(
        layout: *mut PangoLayout,
        description: *const PangoFontDescription,
    );
    fn pango_layout_set_width(layout: *mut PangoLayout, width: c_int);
    fn pango_layout_set_alignment(layout: *mut PangoLayout, alignment: c_int);
    fn pango_layout_set_text(layout: *mut PangoLayout, text: *const c_char, length: c_int);
    fn pango_layout_set_single_paragraph_mode(layout: *mut PangoLayout, setting: c_int);
    fn pango_layout_get_size(layout: *mut PangoLayout, width: *mut c_int, height: *mut c_int);
    fn pango_layout_xy_to_index(
        layout: *mut PangoLayout,
        x: c_int,
        y: c_int,
        index: *mut c_int,
        trailing: *mut c_int,
    ) -> c_int;
    fn pango_layout_get_baseline(layout: *mut PangoLayout) -> c_int;
    fn pango_layout_get_extents(
        layout: *mut PangoLayout,
        ink: *mut PangoRectangle,
        logical: *mut PangoRectangle,
    );
    fn pango_layout_get_font_description(layout: *mut PangoLayout) -> *const PangoFontDescription;
    fn pango_context_get_metrics(
        context: *mut c_void,
        font: *const PangoFontDescription,
        language: *mut c_void,
    ) -> *mut c_void;
    fn pango_font_metrics_get_ascent(metrics: *mut c_void) -> c_int;
    fn pango_font_metrics_get_descent(metrics: *mut c_void) -> c_int;
    fn pango_font_metrics_unref(metrics: *mut c_void);
    fn pango_context_set_base_dir(context: *mut c_void, direction: c_int);
    fn pango_context_set_round_glyph_positions(context: *mut c_void, setting: c_int);
    fn pango_layout_set_auto_dir(layout: *mut PangoLayout, setting: c_int);
    fn pango_layout_set_attributes(layout: *mut PangoLayout, attrs: *mut c_void);
    fn pango_attr_list_new() -> *mut c_void;
    fn pango_attr_list_unref(attrs: *mut c_void);
    fn pango_attr_list_insert(attrs: *mut c_void, attr: *mut PangoAttribute);
    fn pango_attr_list_change(attrs: *mut c_void, attr: *mut PangoAttribute);
    fn pango_attr_font_features_new(features: *const c_char) -> *mut PangoAttribute;
    fn pango_attr_letter_spacing_new(spacing: c_int) -> *mut PangoAttribute;

    fn pango_layout_get_context(layout: *mut PangoLayout) -> *mut c_void;
    fn pango_layout_context_changed(layout: *mut PangoLayout);
    fn pango_language_from_string(tag: *const c_char) -> *mut c_void;
    fn pango_context_set_language(context: *mut c_void, language: *mut c_void);
    #[cfg(windows)]
    fn pango_font_map_changed(map: *mut c_void);
    #[cfg(windows)]
    fn pango_font_map_create_context(map: *mut c_void) -> *mut c_void;
    fn pango_context_set_font_map(context: *mut c_void, map: *mut c_void);
    #[cfg(windows)]
    fn pango_layout_new(context: *mut c_void) -> *mut PangoLayout;
    #[cfg(test)]
    fn pango_layout_get_unknown_glyphs_count(layout: *mut PangoLayout) -> c_int;
    fn pango_language_get_default() -> *mut c_void;
    fn pango_get_log_attrs(
        text: *const c_char,
        length: c_int,
        level: c_int,
        language: *mut c_void,
        attrs: *mut c_uint,
        attrs_len: c_int,
    );
    fn pango_layout_get_line_readonly(
        layout: *mut PangoLayout,
        line: c_int,
    ) -> *mut PangoLayoutLine;
    fn pango_layout_line_get_x_ranges(
        line: *mut PangoLayoutLine,
        start: c_int,
        end: c_int,
        ranges: *mut *mut c_int,
        count: *mut c_int,
    );
}

#[cfg_attr(
    not(windows),
    link(name = "libgobject-2.0.so.0", kind = "dylib", modifiers = "+verbatim")
)]
#[cfg_attr(windows, link(name = "libgobject-2.0-0", kind = "raw-dylib"))]
unsafe extern "C" {
    fn g_object_unref(object: *mut c_void);
}

#[cfg_attr(
    not(windows),
    link(name = "libglib-2.0.so.0", kind = "dylib", modifiers = "+verbatim")
)]
#[cfg_attr(windows, link(name = "libglib-2.0-0", kind = "raw-dylib"))]
unsafe extern "C" {
    fn g_free(memory: *mut c_void);
}

#[derive(Debug)]
pub struct RasterError(String);

impl std::fmt::Display for RasterError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for RasterError {}

fn allocation() -> RasterError {
    RasterError("could not allocate a Cairo or Pango object".to_owned())
}

fn cairo_result(status: c_int) -> Result<(), RasterError> {
    if status == 0 {
        return Ok(());
    }
    // Cairo supplies a static, NUL-terminated description for each status.
    let text = unsafe { CStr::from_ptr(cairo_status_to_string(status)) };
    Err(RasterError(text.to_string_lossy().into_owned()))
}

struct Surface(NonNull<CairoSurface>);

impl Surface {
    fn image(width: c_int, height: c_int) -> Result<Self, RasterError> {
        // The constructor returns an owned surface, including Cairo error surfaces.
        let surface = unsafe { cairo_image_surface_create(ARGB32, width, height) };
        let surface = Self(NonNull::new(surface).ok_or_else(allocation)?);
        cairo_result(unsafe { cairo_surface_status(surface.0.as_ptr()) })?;
        Ok(surface)
    }

    fn write_png(&self, path: &Path) -> Result<(), RasterError> {
        unsafe extern "C" fn write_png_bytes(
            closure: *mut c_void,
            data: *const u8,
            length: c_uint,
        ) -> c_int {
            const CAIRO_STATUS_WRITE_ERROR: c_int = 11;
            if length == 0 {
                return 0;
            }
            let out = unsafe { &mut *closure.cast::<File>() };
            let bytes = unsafe { std::slice::from_raw_parts(data, length as usize) };
            match out.write_all(bytes) {
                Ok(()) => 0,
                Err(_) => CAIRO_STATUS_WRITE_ERROR,
            }
        }

        let mut output = File::create(path).map_err(|error| RasterError(error.to_string()))?;
        cairo_result(unsafe {
            cairo_surface_write_to_png_stream(
                self.0.as_ptr(),
                write_png_bytes,
                (&mut output as *mut File).cast(),
            )
        })
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe { cairo_surface_destroy(self.0.as_ptr()) }
    }
}

struct Context(NonNull<CairoContext>, Option<std::time::Instant>);

impl Context {
    fn new(surface: &Surface) -> Result<Self, RasterError> {
        // cairo_create owns a reference to its target surface.
        let context = unsafe { cairo_create(surface.0.as_ptr()) };
        let context = Self(NonNull::new(context).ok_or_else(allocation)?, None);
        cairo_result(unsafe { cairo_status(context.0.as_ptr()) })?;
        Ok(context)
    }

    fn color(&self, value: Color) {
        let channel = |value| f64::from(value) / 255.0;
        unsafe {
            cairo_set_source_rgba(
                self.0.as_ptr(),
                channel(value.0),
                channel(value.1),
                channel(value.2),
                channel(value.3),
            )
        }
    }

    fn rectangle(&self, rect: Rect) {
        unsafe {
            cairo_rectangle(
                self.0.as_ptr(),
                rect.x,
                rect.y,
                rect.width.max(0.0),
                rect.height.max(0.0),
            )
        }
    }

    fn fill(&self, rect: Rect, color: Color) {
        if color.3 == 0 || rect.width <= 0.0 || rect.height <= 0.0 {
            return;
        }
        self.color(color);
        self.rectangle(rect);
        unsafe { cairo_fill(self.0.as_ptr()) }
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        unsafe { cairo_destroy(self.0.as_ptr()) }
    }
}

pub(crate) fn draw_canvas(
    bitmap: &mut crate::resources::RasterImage,
    style: &crate::html::canvas::CanvasTextStyle,
    command: crate::html::canvas::CanvasDraw<'_>,
) -> Result<(), RasterError> {
    use crate::html::canvas::{CanvasDraw, RectOp};

    let surface = unsafe {
        cairo_image_surface_create_for_data(
            bitmap.pixels.as_mut_ptr(),
            ARGB32,
            bitmap.width as i32,
            bitmap.height as i32,
            bitmap.width as i32 * 4,
        )
    };
    let surface = Surface(NonNull::new(surface).ok_or_else(allocation)?);
    cairo_result(unsafe { cairo_surface_status(surface.0.as_ptr()) })?;
    let context = Context::new(&surface)?;
    let cairo = context.0.as_ptr();
    unsafe { cairo_save(cairo) };
    // Clips accumulate: Cairo intersects each new clip with the previous one.
    for clip in &style.clip {
        unsafe {
            cairo_new_path(cairo);
            trace_path(cairo, clip);
            cairo_clip(cairo);
        }
    }
    let alpha = style.global_alpha.clamp(0.0, 1.0);
    let stroke = match command {
        CanvasDraw::Path { stroke, .. } | CanvasDraw::Text { stroke, .. } => stroke,
        CanvasDraw::Rect(_, op) => matches!(op, RectOp::Stroke),
        CanvasDraw::Image { .. } => false,
    };
    set_source(
        &context,
        if stroke { style.stroke } else { style.fill },
        alpha,
    );
    if stroke {
        unsafe {
            cairo_set_line_width(cairo, style.line_width);
            cairo_set_line_cap(
                cairo,
                match style.line_cap {
                    "round" => 1,
                    "square" => 2,
                    _ => 0,
                },
            );
            cairo_set_line_join(
                cairo,
                match style.line_join {
                    "round" => 1,
                    "bevel" => 2,
                    _ => 0,
                },
            );
            cairo_set_miter_limit(
                cairo,
                if style.miter_limit > 0.0 {
                    style.miter_limit
                } else {
                    10.0
                },
            );
            if !style.dash.is_empty() && style.dash.iter().any(|value| *value > 0.0) {
                let dashes = style
                    .dash
                    .iter()
                    .map(|value| value.max(0.0))
                    .collect::<Vec<_>>();
                cairo_set_dash(
                    cairo,
                    dashes.as_ptr(),
                    dashes.len() as i32,
                    style.dash_offset,
                );
            }
        }
    }
    match command {
        CanvasDraw::Path { path, even_odd, .. } => unsafe {
            cairo_new_path(cairo);
            trace_path(cairo, path);
            if stroke {
                cairo_stroke(cairo);
            } else {
                cairo_set_fill_rule(cairo, i32::from(even_odd));
                cairo_fill(cairo);
            }
        },
        CanvasDraw::Rect([x, y, w, h], op) => unsafe {
            cairo_new_path(cairo);
            cairo_rectangle(cairo, x, y, w, h);
            match op {
                RectOp::Stroke => cairo_stroke(cairo),
                RectOp::Fill => cairo_fill(cairo),
                RectOp::Clear => {
                    cairo_set_operator(cairo, 0); // CAIRO_OPERATOR_CLEAR
                    cairo_fill(cairo);
                }
            }
        },
        CanvasDraw::Text {
            text,
            x,
            y,
            max_width,
            ..
        } => {
            let mut shaper = Shaper::new(&context)?;
            shaper.configure(&style.font, text);
            let metrics = shaper.metrics();
            let width = max_width.map_or(metrics.advance, |max| max.min(metrics.advance));
            let x = x - match style.align {
                "center" => width / 2.0,
                "right" => width,
                "end" if style.direction != "rtl" => width,
                "start" if style.direction == "rtl" => width,
                _ => 0.0,
            };
            let top = match style.baseline {
                "top" => y,
                "hanging" => y - metrics.ascent * 0.2,
                "middle" => y - (metrics.ascent + metrics.descent) / 2.0,
                "bottom" | "ideographic" => y - metrics.ascent - metrics.descent,
                _ => y - metrics.ascent,
            };
            unsafe {
                cairo_save(cairo);
                cairo_translate(cairo, x, top);
                if metrics.advance > 0.0 {
                    cairo_scale(cairo, width / metrics.advance, 1.0);
                }
                if stroke {
                    pango_cairo_layout_path(cairo, shaper.layout.as_ptr());
                    cairo_stroke(cairo);
                } else {
                    pango_cairo_show_layout(cairo, shaper.layout.as_ptr());
                }
                cairo_restore(cairo);
            }
        }
        CanvasDraw::Image {
            pixels,
            stride,
            width,
            height,
            source,
            dest,
            transform,
        } => {
            let [sx, sy, sw, sh] = source;
            let [dx, dy, dw, dh] = dest;
            if sw <= 0.0 || sh <= 0.0 || dw <= 0.0 || dh <= 0.0 || width == 0 || height == 0 {
                unsafe { cairo_restore(cairo) };
                return Ok(());
            }
            let image_surface = unsafe {
                cairo_image_surface_create_for_data(
                    pixels.as_ptr() as *mut u8,
                    ARGB32,
                    width as i32,
                    height as i32,
                    stride as i32,
                )
            };
            let image_surface = Surface(NonNull::new(image_surface).ok_or_else(allocation)?);
            if unsafe { cairo_surface_status(image_surface.0.as_ptr()) } != 0 {
                unsafe { cairo_restore(cairo) };
                return Ok(());
            }
            let pattern = unsafe { cairo_pattern_create_for_surface(image_surface.0.as_ptr()) };
            if pattern.is_null() {
                unsafe { cairo_restore(cairo) };
                return Ok(());
            }
            // Cairo's pattern matrix maps user space to pattern space, so it is
            // the inverse of "source pixels -> dest rect -> device space".
            let kx = dw / sw;
            let ky = dh / sh;
            let origin_x = dx - sx * kx;
            let origin_y = dy - sy * ky;
            let [a, b, c, d, e, f] = transform;
            let determinant = a * d - b * c;
            if determinant.abs() < 1e-12 {
                unsafe {
                    cairo_pattern_destroy(pattern);
                    cairo_restore(cairo);
                }
                return Ok(());
            }
            // Inverse of the canvas transform (device space -> user space).
            let inverse = Matrix {
                xx: d / determinant,
                yx: -b / determinant,
                xy: -c / determinant,
                yy: a / determinant,
                x0: (c * f - d * e) / determinant,
                y0: (b * e - a * f) / determinant,
            };
            let matrix = Matrix {
                xx: inverse.xx / kx,
                yx: inverse.yx / ky,
                xy: inverse.xy / kx,
                yy: inverse.yy / ky,
                x0: inverse.x0 / kx - origin_x / kx,
                y0: inverse.y0 / ky - origin_y / ky,
            };
            unsafe {
                cairo_pattern_set_matrix(pattern, &matrix);
                cairo_new_path(cairo);
                let corner = |x: f64, y: f64| {
                    cairo_line_to(cairo, a * x + c * y + e, b * x + d * y + f);
                };
                cairo_move_to(cairo, a * dx + c * dy + e, b * dx + d * dy + f);
                corner(dx + dw, dy);
                corner(dx + dw, dy + dh);
                corner(dx, dy + dh);
                cairo_close_path(cairo);
                cairo_clip(cairo);
                cairo_set_source(cairo, pattern);
                cairo_paint_with_alpha(cairo, alpha);
                cairo_pattern_destroy(pattern);
            }
        }
    }
    unsafe {
        cairo_restore(cairo);
        cairo_surface_flush(surface.0.as_ptr());
    }
    cairo_result(unsafe { cairo_status(cairo) })
}

fn trace_path(cairo: *mut CairoContext, parts: &[crate::html::canvas::PathPart]) {
    use crate::html::canvas::PathPart;
    for part in parts {
        match *part {
            PathPart::Move(x, y) => unsafe { cairo_move_to(cairo, x, y) },
            PathPart::Line(x, y) => unsafe { cairo_line_to(cairo, x, y) },
            PathPart::Rect([x, y, w, h]) => unsafe { cairo_rectangle(cairo, x, y, w, h) },
            PathPart::Arc([x, y, r, start, end], reverse) => {
                use std::f64::consts::TAU;
                let delta = end - start;
                if reverse {
                    let length = if -delta >= TAU {
                        TAU
                    } else {
                        (-delta).rem_euclid(TAU)
                    };
                    unsafe { cairo_arc_negative(cairo, x, y, r, start, start - length) };
                } else {
                    let length = if delta >= TAU {
                        TAU
                    } else {
                        delta.rem_euclid(TAU)
                    };
                    unsafe { cairo_arc(cairo, x, y, r, start, start + length) };
                }
            }
            PathPart::Close => unsafe { cairo_close_path(cairo) },
        }
    }
}

fn set_source(context: &Context, value: Color, alpha: f64) {
    let channel = |value: u8| f64::from(value) / 255.0;
    unsafe {
        cairo_set_source_rgba(
            context.0.as_ptr(),
            channel(value.0),
            channel(value.1),
            channel(value.2),
            channel(value.3) * alpha,
        )
    }
}

struct Shaper {
    paint_direction: Option<bool>,
    layout: NonNull<PangoLayout>,
    font: Option<Font>,
    web_fonts: Option<std::sync::Arc<crate::fonts::WebFonts>>,
    font_map: Option<NonNull<c_void>>,
}

#[cfg(windows)]
struct FontMap(NonNull<c_void>);

#[cfg(windows)]
impl Drop for FontMap {
    fn drop(&mut self) {
        unsafe { g_object_unref(self.0.as_ptr()) };
    }
}

#[cfg(windows)]
thread_local! {
    static FONT_MAP: Option<FontMap> = NonNull::new(unsafe {
        pango_cairo_font_map_new_for_font_type(1) // CAIRO_FONT_TYPE_FT
    }).map(FontMap);
}
// Font registration is process-wide, but Pango keeps a map per thread.
// Settings may be saved on a different thread from measuring and painting.
static FONT_GENERATION: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
thread_local! {
    static LOCAL_FONT_GENERATION: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(crate) fn refresh_ui_fonts() {
    FONT_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Release);
    sync_font_map();
}

#[cfg(target_os = "linux")]
pub(crate) fn release_thread_font_map() {
    // SAFETY: NULL releases this thread's default font map. Pango preserves
    // any live references and creates a new map when the thread needs one.
    unsafe { pango_cairo_font_map_set_default(std::ptr::null_mut()) };
}

fn sync_font_map() {
    let generation = FONT_GENERATION.load(std::sync::atomic::Ordering::Acquire);
    if LOCAL_FONT_GENERATION.with(|local| local.replace(generation)) == generation {
        return;
    }
    // Fontconfig caches the sorted fallback set, including negative matches.
    #[cfg(not(windows))]
    unsafe {
        pango_fc_font_map_config_changed(pango_cairo_font_map_get_default())
    };
    #[cfg(windows)]
    unsafe {
        pango_font_map_changed(pango_cairo_font_map_get_default())
    };
    #[cfg(windows)]
    FONT_MAP.with(|map| {
        if let Some(map) = map {
            unsafe { pango_fc_font_map_config_changed(map.0.as_ptr()) };
        }
    });
}

fn create_text_layout(cairo: &Context) -> *mut PangoLayout {
    sync_font_map();
    #[cfg(windows)]
    {
        let layout = FONT_MAP.with(|font_map| {
            let map = font_map.as_ref()?;
            unsafe {
                let context = NonNull::new(pango_font_map_create_context(map.0.as_ptr()))?;
                pango_cairo_update_context(cairo.0.as_ptr(), context.as_ptr());
                let layout = pango_layout_new(context.as_ptr());
                g_object_unref(context.as_ptr());
                NonNull::new(layout)
            }
        });
        if let Some(layout) = layout {
            return layout.as_ptr();
        }
    }
    unsafe { pango_cairo_create_layout(cairo.0.as_ptr()) }
}

impl Shaper {
    const SCALE: f64 = 1024.0;

    fn new(context: &Context) -> Result<Self, RasterError> {
        // Pages without @font-face keep the shared system map and its glyph
        // caches. A private map is allocated lazily when this shaper first sees
        // a document font, so ordinary tiles do not rebuild the font database.
        let layout = NonNull::new(create_text_layout(context)).ok_or_else(allocation)?;
        unsafe {
            // Measure and paint using the same fractional glyph advances.
            pango_context_set_round_glyph_positions(pango_layout_get_context(layout.as_ptr()), 0);
            pango_layout_set_single_paragraph_mode(layout.as_ptr(), 1);
        }
        Ok(Self {
            layout,
            paint_direction: None,
            font: None,
            web_fonts: None,
            font_map: None,
        })
    }

    fn configure(&mut self, font: &Font, text: &str) {
        self.configure_base(font, text);
        if font.letter_spacing != 0.0 || font.word_spacing != 0.0 {
            self.apply_spacing(text, font.letter_spacing, font.word_spacing);
        }
    }

    fn apply_spacing(&mut self, text: &str, letter_spacing: f64, word_spacing: f64) {
        let layout = self.layout.as_ptr();
        unsafe {
            let features = self.font.as_ref().map_or("", |font| font.features.as_str());
            if letter_spacing != 0.0 || word_spacing != 0.0 || !features.is_empty() {
                let units = |spacing: f64| (spacing * Shaper::SCALE).round() as c_int;
                let attrs = pango_attr_list_new();
                if !attrs.is_null() {
                    if !features.is_empty()
                        && let Ok(features) = std::ffi::CString::new(features)
                    {
                        let feature = pango_attr_font_features_new(features.as_ptr());
                        if !feature.is_null() {
                            pango_attr_list_insert(attrs, feature);
                        }
                    }
                    if letter_spacing != 0.0 {
                        let letters = pango_attr_letter_spacing_new(units(letter_spacing));
                        pango_attr_list_insert(attrs, letters);
                    }
                    if word_spacing != 0.0 {
                        for (index, ch) in text.char_indices() {
                            if matches!(ch, ' ' | '\u{00a0}') {
                                let space = pango_attr_letter_spacing_new(units(
                                    letter_spacing + word_spacing,
                                ));
                                (*space).start_index = index as c_uint;
                                (*space).end_index = (index + ch.len_utf8()) as c_uint;
                                pango_attr_list_change(attrs, space);
                            }
                        }
                    }
                    pango_layout_set_attributes(layout, attrs);
                    pango_attr_list_unref(attrs);
                }
            }
        }
    }

    fn configure_base(&mut self, font: &Font, text: &str) {
        // Pango consumes valid UTF-8 and copies both the font description and text.
        let layout = self.layout.as_ptr();
        if self.font.as_ref() != Some(font) {
            if self.font.as_ref().and_then(|font| font.web_context) != font.web_context {
                let web_fonts = font.web_context.and_then(crate::fonts::WebFonts::lookup);
                if self.font_map.is_none() && web_fonts.is_some() {
                    self.font_map =
                        NonNull::new(unsafe { pango_cairo_font_map_new_for_font_type(1) });
                }
                if let Some(map) = self.font_map {
                    unsafe {
                        pango_fc_font_map_set_config(
                            map.as_ptr(),
                            web_fonts
                                .as_ref()
                                .map_or(std::ptr::null_mut(), |fonts| fonts.config()),
                        );
                        pango_context_set_font_map(pango_layout_get_context(layout), map.as_ptr());
                        pango_layout_context_changed(layout);
                    }
                }
                self.web_fonts = web_fonts;
            }
            let family =
                CString::new(text_font_families(font)).unwrap_or_else(|_| CString::from(c"serif"));
            unsafe {
                if self
                    .font
                    .as_ref()
                    .and_then(|previous| previous.language.as_deref())
                    != font.language.as_deref()
                {
                    let tag = font
                        .language
                        .as_deref()
                        .and_then(|tag| CString::new(tag).ok());
                    let language = tag.as_ref().map_or(std::ptr::null_mut(), |tag| {
                        pango_language_from_string(tag.as_ptr())
                    });
                    pango_context_set_language(pango_layout_get_context(layout), language);
                    pango_layout_context_changed(layout);
                }
                let description = pango_font_description_new();
                pango_font_description_set_family(description, family.as_ptr());
                pango_font_description_set_absolute_size(description, font.size * Self::SCALE);
                pango_font_description_set_weight(description, font.weight);
                pango_font_description_set_style(description, if font.italic { 2 } else { 0 });
                pango_layout_set_font_description(layout, description);
                pango_font_description_free(description);
            }
            self.font = Some(font.clone());
        }
        let sanitized;
        let text = if text.contains('\0') {
            sanitized = text.replace('\0', "\u{fffd}");
            &sanitized
        } else {
            text
        };
        let mut length = text.len().min(c_int::MAX as usize);
        while !text.is_char_boundary(length) {
            length -= 1;
        }
        let bytes = if length == 0 {
            c"".as_ptr()
        } else {
            text.as_ptr().cast()
        };
        unsafe {
            pango_layout_set_attributes(layout, std::ptr::null_mut());
            pango_layout_set_text(layout, bytes, length as c_int);
        }
        if !font.features.is_empty() {
            self.apply_spacing(text, 0.0, 0.0);
        }
    }

    fn metrics(&self) -> TextMetrics {
        let mut advance = 0;
        let mut height = 0;
        let baseline = unsafe {
            pango_layout_get_size(self.layout.as_ptr(), &mut advance, &mut height);
            pango_layout_get_baseline(self.layout.as_ptr())
        };
        TextMetrics {
            advance: f64::from(advance) / Self::SCALE,
            ascent: f64::from(baseline) / Self::SCALE,
            descent: f64::from(height - baseline) / Self::SCALE,
        }
    }
}

fn text_font_families(font: &Font) -> String {
    #[cfg(windows)]
    let japanese = font
        .language
        .as_deref()
        .and_then(|tag| tag.split('-').next())
        .is_some_and(|language| language.eq_ignore_ascii_case("ja"));
    let context = font.web_context.and_then(crate::fonts::WebFonts::lookup);
    let resolved = font
        .family
        .split(',')
        .map(|family| {
            context
                .as_ref()
                .and_then(|context| context.family(family))
                .unwrap_or(family)
        })
        .collect::<Vec<_>>()
        .join(",");
    let families = resolved
        .split(',')
        .map(str::trim)
        .enumerate()
        .filter_map(|(index, family)| {
            let lower = family.to_ascii_lowercase();
            // Pango prioritizes explicit emoji families for keycap bases, including
            // ordinary digits and spaces. Keep a trailing emoji face in system fallback.
            if index != 0
                && matches!(
                    lower.as_str(),
                    "emoji"
                        | "apple color emoji"
                        | "segoe ui emoji"
                        | "noto color emoji"
                        | "twemoji mozilla"
                )
            {
                return None;
            }
            #[cfg(windows)]
            let family = match lower.as_str() {
                "system-ui" => "Segoe UI,sans-serif",
                "sans-serif" => "Arial,sans-serif",
                "serif" => "Times New Roman,serif",
                "monospace" => "Consolas,monospace",
                _ => family,
            };
            Some(family)
        })
        .collect::<Vec<_>>()
        .join(",");
    #[cfg(windows)]
    if japanese
        && font.family.split(',').next().is_some_and(|first| {
            matches!(
                first.trim().to_ascii_lowercase().as_str(),
                "system-ui" | "sans-serif" | "arial" | "segoe ui" | "helvetica"
            )
        })
    {
        // Pango may select an English language for a Latin run inside Japanese text.
        // Keep both runs on the same primary family before Pango selects a fallback.
        return format!("Noto Sans JP,{families}");
    }
    families
}

impl Drop for Shaper {
    fn drop(&mut self) {
        unsafe {
            g_object_unref(self.layout.as_ptr().cast());
            if let Some(map) = self.font_map {
                g_object_unref(map.as_ptr());
            }
        }
    }
}

// Bound the retained text as well as the number of distinct measurements.
const METRICS_CACHE_BYTES: usize = 2 * 1024 * 1024;
const METRICS_CACHE_ENTRIES: usize = 16_384;

#[derive(Hash, PartialEq, Eq)]
struct MetricsKey<F, T> {
    family: F,
    size: u64,
    weight: i32,
    italic: bool,
    language: Option<F>,
    features: F,
    web_context: Option<u64>,
    text: T,
}

type OwnedMetricsKey = MetricsKey<Box<str>, Box<str>>;

impl<'a> MetricsKey<&'a str, &'a str> {
    fn new(font: &'a Font, text: &'a str) -> Self {
        Self {
            family: &font.family,
            size: font.size.to_bits(),
            weight: font.weight,
            italic: font.italic,
            language: font.language.as_deref(),
            features: &font.features,
            web_context: font.web_context,
            text,
        }
    }

    fn owned(&self) -> OwnedMetricsKey {
        OwnedMetricsKey {
            family: self.family.into(),
            size: self.size,
            weight: self.weight,
            italic: self.italic,
            language: self.language.map(Into::into),
            features: self.features.into(),
            web_context: self.web_context,
            text: self.text.into(),
        }
    }

    fn cost(&self) -> usize {
        std::mem::size_of::<OwnedMetricsKey>()
            + std::mem::size_of::<TextMetrics>()
            + self.family.len()
            + self.language.map_or(0, str::len)
            + self.features.len()
            + self.text.len()
    }
}

impl indexmap::Equivalent<OwnedMetricsKey> for MetricsKey<&str, &str> {
    fn equivalent(&self, key: &OwnedMetricsKey) -> bool {
        self == &MetricsKey {
            family: key.family.as_ref(),
            size: key.size,
            weight: key.weight,
            italic: key.italic,
            language: key.language.as_deref(),
            features: key.features.as_ref(),
            web_context: key.web_context,
            text: key.text.as_ref(),
        }
    }
}

pub struct RasterMeasurer {
    shaper: Shaper,
    _context: Context,
    metrics_cache: indexmap::IndexMap<Arc<OwnedMetricsKey>, (TextMetrics, usize, bool)>,
    metrics_order: std::collections::VecDeque<Arc<OwnedMetricsKey>>,
    metrics_bytes: usize,
    font_generation: usize,
}

impl indexmap::Equivalent<Arc<OwnedMetricsKey>> for MetricsKey<&str, &str> {
    fn equivalent(&self, key: &Arc<OwnedMetricsKey>) -> bool {
        indexmap::Equivalent::equivalent(self, key.as_ref())
    }
}

impl RasterMeasurer {
    pub fn new() -> Result<Self, RasterError> {
        let image = Surface::image(1, 1)?;
        let context = Context::new(&image)?;
        let shaper = Shaper::new(&context)?;
        Ok(Self {
            shaper,
            _context: context,
            metrics_cache: indexmap::IndexMap::new(),
            metrics_order: std::collections::VecDeque::new(),
            metrics_bytes: 0,
            font_generation: FONT_GENERATION.load(std::sync::atomic::Ordering::Acquire),
        })
    }
}

impl RasterMeasurer {
    pub(crate) fn text_ranges(
        &mut self,
        font: &Font,
        text: &str,
        start: usize,
        end: usize,
    ) -> Vec<(f64, f64)> {
        // Match the byte indices of the text supplied to Pango.
        let byte_index = |index: usize| {
            if text.contains('\0') {
                index
                    + 2 * text.as_bytes()[..index]
                        .iter()
                        .filter(|&&byte| byte == 0)
                        .count()
            } else {
                index
            }
        };
        let (Ok(start), Ok(end)) = (
            c_int::try_from(byte_index(start)),
            c_int::try_from(byte_index(end)),
        ) else {
            return Vec::new();
        };
        self.shaper.configure(font, text);
        unsafe {
            let line = pango_layout_get_line_readonly(self.shaper.layout.as_ptr(), 0);
            if line.is_null() {
                return Vec::new();
            }
            let mut ranges = std::ptr::null_mut();
            let mut count = 0;
            pango_layout_line_get_x_ranges(line, start, end, &mut ranges, &mut count);
            if ranges.is_null() {
                return Vec::new();
            }
            let pairs = std::slice::from_raw_parts(ranges, 2 * count.max(0) as usize)
                .chunks_exact(2)
                .map(|range| {
                    (
                        f64::from(range[0]) / Shaper::SCALE,
                        f64::from(range[1]) / Shaper::SCALE,
                    )
                })
                .collect();
            g_free(ranges.cast());
            pairs
        }
    }

    pub(crate) fn text_offset(&mut self, font: &Font, text: &str, x: f64) -> usize {
        let (index, trailing) = self.text_index(font, text, x);
        text.get(index..)
            .and_then(|rest| {
                rest.char_indices()
                    .nth(trailing)
                    .map(|(offset, _)| index + offset)
            })
            .unwrap_or(text.len())
    }

    pub(crate) fn text_character(&mut self, font: &Font, text: &str, x: f64) -> usize {
        self.text_index(font, text, x).0
    }

    fn text_index(&mut self, font: &Font, text: &str, x: f64) -> (usize, usize) {
        self.shaper.configure(font, text);
        let (mut byte, mut trailing) = (0, 0);
        unsafe {
            pango_layout_xy_to_index(
                self.shaper.layout.as_ptr(),
                (x * Shaper::SCALE).round() as c_int,
                0,
                &mut byte,
                &mut trailing,
            );
        }
        let mut index = byte.max(0) as usize;
        if text.contains('\0') {
            let mut shaped = 0;
            index = text
                .char_indices()
                .find_map(|(index, character)| {
                    let previous = shaped;
                    shaped += if character == '\0' {
                        3
                    } else {
                        character.len_utf8()
                    };
                    (previous <= byte as usize && (byte as usize) < shaped).then_some(index)
                })
                .unwrap_or(text.len());
        }
        (index.min(text.len()), trailing.max(0) as usize)
    }
}

/// Paint a square alpha mask with the surrounding widget's current foreground color.
pub(crate) unsafe fn draw_symbol(
    context: *mut c_void,
    mask: &[u8],
    size: c_int,
    rect: Rect,
    [red, green, blue, alpha]: [f64; 4],
) {
    let context = context.cast();
    unsafe {
        // A8 uses one byte per pixel and requires a stride aligned to four bytes.
        let surface =
            cairo_image_surface_create_for_data(mask.as_ptr().cast_mut(), A8, size, size, size);
        cairo_save(context);
        cairo_translate(context, rect.x, rect.y);
        cairo_scale(
            context,
            rect.width / f64::from(size),
            rect.height / f64::from(size),
        );
        cairo_set_source_rgba(context, red, green, blue, alpha);
        cairo_mask_surface(context, surface, 0.0, 0.0);
        cairo_restore(context);
        cairo_surface_destroy(surface);
    }
}

pub(crate) unsafe fn draw_selection(
    context: *mut c_void,
    rects: &[Rect],
    scale: f64,
    scroll: [f64; 2],
    viewport: Rect,
) {
    let context: *mut CairoContext = context.cast();
    unsafe {
        cairo_save(context);
        cairo_rectangle(
            context,
            viewport.x,
            viewport.y,
            viewport.width,
            viewport.height,
        );
        cairo_clip(context);
        cairo_translate(context, -scroll[0], -scroll[1]);
        cairo_scale(context, scale, scale);
        cairo_set_source_rgba(context, 0.12, 0.42, 0.88, 0.35);
        for rect in rects {
            cairo_rectangle(context, rect.x, rect.y, rect.width, rect.height);
        }
        cairo_fill(context);
        cairo_restore(context);
    }
}

/// Draws translucent hit markers using the GTK drawing callback's live context.
pub(crate) unsafe fn draw_highlights(
    context: *mut c_void,
    matches: &[Vec<Rect>],
    selected: usize,
    scale: f64,
    scroll: [f64; 2],
    viewport: Rect,
) {
    let context: *mut CairoContext = context.cast();
    unsafe {
        cairo_save(context);
        cairo_rectangle(
            context,
            viewport.x,
            viewport.y,
            viewport.width,
            viewport.height,
        );
        cairo_clip(context);
        cairo_translate(context, -scroll[0], -scroll[1]);
        cairo_scale(context, scale, scale);
        for (index, rects) in matches.iter().enumerate() {
            let color = if index == selected {
                (1.0, 0.57, 0.12, 0.66)
            } else {
                (1.0, 0.86, 0.26, 0.46)
            };
            cairo_set_source_rgba(context, color.0, color.1, color.2, color.3);
            for rect in rects {
                cairo_rectangle(context, rect.x, rect.y, rect.width, rect.height);
            }
            cairo_fill(context);
        }
        cairo_restore(context);
    }
}

thread_local! {
    /// Diagnostic counters for `KAZE_TRACE`.
    pub(crate) static MEASURE_NANOS: std::cell::Cell<f64> = const { std::cell::Cell::new(0.0) };
    pub(crate) static MEASURE_CALLS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

fn spacing_width(text: &str, letter_spacing: f64, word_spacing: f64) -> f64 {
    // CSS text spacing is measured through the final grapheme cluster.
    let letters = if letter_spacing == 0.0 {
        0.0
    } else {
        (if text.is_ascii() && !text.contains('\r') {
            text.len()
        } else {
            grapheme_ends(text).len()
        }) as f64
            * letter_spacing
    };
    let words = if word_spacing == 0.0 {
        0.0
    } else {
        text.chars()
            .filter(|&ch| matches!(ch, ' ' | '\u{00a0}'))
            .count() as f64
            * word_spacing
    };
    letters + words
}

impl TextMeasurer for RasterMeasurer {
    fn measure(&mut self, font: &Font, text: &str) -> TextMetrics {
        if font.size == 0.0 {
            return TextMetrics::default();
        }
        MEASURE_CALLS.with(|calls| calls.set(calls.get() + 1));
        let generation = FONT_GENERATION.load(std::sync::atomic::Ordering::Acquire);
        if generation != self.font_generation {
            let shaper = Shaper::new(&self._context);
            if let Ok(shaper) = shaper {
                self.shaper = shaper;
                self.metrics_cache.clear();
                self.metrics_order.clear();
                self.metrics_bytes = 0;
                self.font_generation = generation;
            }
        }
        // Cache the unspaced advances. CSS spacing applies through the end
        // of the final grapheme, including for a one-space inline fragment.
        let spaced = |mut metrics: TextMetrics| {
            metrics.advance = (metrics.advance
                + spacing_width(text, font.letter_spacing, font.word_spacing))
            .max(0.0);
            metrics
        };
        let key = MetricsKey::new(font, text);
        if let Some((metrics, _, recently_used)) = self.metrics_cache.get_mut(&key) {
            *recently_used = true;
            return spaced(*metrics);
        }
        let started = std::time::Instant::now();
        self.shaper.configure_base(font, text);
        let metrics = self.shaper.metrics();
        MEASURE_NANOS.with(|nanos| nanos.set(nanos.get() + started.elapsed().as_secs_f64() * 1e3));
        let cost = key.cost();
        if cost <= METRICS_CACHE_BYTES {
            while self.metrics_bytes + cost > METRICS_CACHE_BYTES
                || self.metrics_cache.len() >= METRICS_CACHE_ENTRIES
            {
                let oldest = self.metrics_order.pop_front().expect("cache has entries");
                if let Some((_, _, recently_used)) = self.metrics_cache.get_mut(&oldest)
                    && *recently_used
                {
                    *recently_used = false;
                    self.metrics_order.push_back(oldest);
                } else if let Some((_, cost, _)) = self.metrics_cache.swap_remove(&oldest) {
                    self.metrics_bytes -= cost;
                }
            }
            let key = Arc::new(key.owned());
            self.metrics_cache
                .insert(Arc::clone(&key), (metrics, cost, false));
            self.metrics_order.push_back(key);
            self.metrics_bytes += cost;
        }
        spaced(metrics)
    }
}

#[derive(Default)]
pub(crate) struct CanvasTextMetrics {
    pub width: f64,
    pub ink: Rect,
    pub font_ascent: f64,
    pub font_descent: f64,
}

pub(crate) fn canvas_text_metrics(
    font: &Font,
    text: &str,
    rtl: bool,
    letter_spacing: f64,
    word_spacing: f64,
) -> Result<CanvasTextMetrics, RasterError> {
    use std::cell::RefCell;
    thread_local! {
        static MEASURER: RefCell<Option<(RasterMeasurer, bool)>> = const { RefCell::new(None) };
    }
    let text = text.replace(['\t', '\n', '\r', '\x0c'], " ");
    let text = text.replace('\0', "\u{fffd}");
    crate::fonts::initialize();
    MEASURER.with(|state| {
        let mut state = state.borrow_mut();
        if state.is_none() {
            *state = Some((RasterMeasurer::new()?, false));
            let shaper = &state.as_ref().unwrap().0.shaper;
            unsafe {
                let layout = shaper.layout.as_ptr();
                pango_layout_set_auto_dir(layout, 0);
                pango_context_set_round_glyph_positions(pango_layout_get_context(layout), 0);
                pango_layout_context_changed(layout);
            };
        }
        let (measurer, previous_rtl) = state.as_mut().unwrap();
        let shaper = &mut measurer.shaper;
        let layout = shaper.layout.as_ptr();
        shaper.configure_base(font, &text);
        let context = unsafe { pango_layout_get_context(layout) };
        if *previous_rtl != rtl {
            unsafe {
                pango_context_set_base_dir(context, i32::from(rtl));
                pango_layout_context_changed(layout);
            }
            *previous_rtl = rtl;
        }

        let mut advance = 0;
        let mut ink = PangoRectangle::default();
        let mut ink_baseline = 0;
        let mut font_ascent = 0;
        let mut font_descent = 0;
        unsafe {
            if font.size > 0.0 {
                pango_layout_get_size(layout, &mut advance, std::ptr::null_mut());
                shaper.apply_spacing(&text, letter_spacing, word_spacing);
                pango_layout_get_extents(layout, &mut ink, std::ptr::null_mut());
                ink_baseline = pango_layout_get_baseline(layout);
                let metrics = pango_context_get_metrics(
                    context,
                    pango_layout_get_font_description(layout),
                    std::ptr::null_mut(),
                );
                if !metrics.is_null() {
                    font_ascent = pango_font_metrics_get_ascent(metrics);
                    font_descent = pango_font_metrics_get_descent(metrics);
                    pango_font_metrics_unref(metrics);
                }
            }
        }
        let pixels = |value| f64::from(value) / Shaper::SCALE;
        let width = pixels(advance) + spacing_width(&text, letter_spacing, word_spacing);
        Ok(CanvasTextMetrics {
            width,
            ink: if ink.width == 0 && ink.height == 0 {
                Rect::default()
            } else {
                Rect {
                    x: pixels(ink.x),
                    y: pixels(ink.y) - pixels(ink_baseline),
                    width: pixels(ink.width),
                    height: pixels(ink.height),
                }
            },
            font_ascent: pixels(font_ascent),
            font_descent: pixels(font_descent),
        })
    })
}

/// Returns the UTF-8 end offset of each extended grapheme cluster.
pub(crate) fn grapheme_ends(text: &str) -> Vec<usize> {
    if text.is_ascii() {
        return (1..=text.len())
            .filter(|&end| text.as_bytes().get(end - 1..end + 1) != Some(b"\r\n"))
            .collect();
    }
    let Some(attrs) = log_attributes(text) else {
        return vec![text.len()];
    };
    text.char_indices()
        .zip(attrs)
        .skip(1)
        .filter_map(|((offset, _), attr)| log_flag(attr, 4).then_some(offset))
        .chain(std::iter::once(text.len()))
        .collect()
}

pub(crate) fn word_at(text: &str, byte: usize) -> Option<Range<usize>> {
    let attrs = log_attributes(text)?;
    let mut word_start = None;
    let mut cursor = 0;
    let mut grapheme = None;
    for (offset, attr) in text
        .char_indices()
        .map(|(i, _)| i)
        .chain([text.len()])
        .zip(attrs)
    {
        if log_flag(attr, 6)
            && let Some(start) = word_start.take()
            && (start..offset).contains(&byte)
        {
            return Some(start..offset);
        }
        if log_flag(attr, 5) {
            word_start = Some(offset);
        }
        if log_flag(attr, 4) {
            if offset > byte {
                grapheme.get_or_insert(cursor..offset);
            }
            cursor = offset;
        }
    }
    grapheme
}

fn log_flag(bits: c_uint, index: u32) -> bool {
    // PangoLogAttr uses an unsigned C bitfield.
    let shift = if cfg!(target_endian = "little") {
        index
    } else {
        31 - index
    };
    bits & (1 << shift) != 0
}

fn log_attributes(text: &str) -> Option<Vec<c_uint>> {
    let length = c_int::try_from(text.len()).ok()?;
    let mut attrs = vec![0; text.chars().count() + 1];
    // Embedded NULs terminate Pango's character scan. A one-byte space keeps all byte offsets.
    let source = text.replace('\0', " ");
    let source = CString::new(source).expect("NUL bytes were replaced");
    unsafe {
        pango_get_log_attrs(
            source.as_ptr(),
            length,
            -1,
            pango_language_get_default(),
            attrs.as_mut_ptr(),
            attrs.len() as c_int,
        );
    }
    Some(attrs)
}

/// Produces an A4 PDF of the laid-out page using the existing Cairo painter.
pub(crate) fn page_pdf(page: &LayoutPage) -> Result<Vec<u8>, RasterError> {
    const PDF_BYTES: usize = 64 * 1024 * 1024;
    const PAPER_WIDTH: f64 = 595.28;
    const PAPER_HEIGHT: f64 = 841.89;
    const MARGIN: f64 = 28.35;
    unsafe extern "C" fn write_pdf(closure: *mut c_void, data: *const u8, length: c_uint) -> c_int {
        const WRITE_ERROR: c_int = 11;
        if length == 0 {
            return 0;
        }
        let output = unsafe { &mut *closure.cast::<Vec<u8>>() };
        let length = length as usize;
        if length > PDF_BYTES.saturating_sub(output.len()) || output.try_reserve(length).is_err() {
            return WRITE_ERROR;
        }
        output.extend_from_slice(unsafe { std::slice::from_raw_parts(data, length) });
        0
    }

    let content_width = PAPER_WIDTH - 2.0 * MARGIN;
    let content_height = PAPER_HEIGHT - 2.0 * MARGIN;
    if !page.container.width.is_finite()
        || page.container.width <= 0.0
        || !page.container.height.is_finite()
        || page.container.height < 0.0
    {
        return Err(RasterError(
            crate::ui!(
                "印刷するページの寸法が無効です。",
                "Invalid print dimensions."
            )
            .into(),
        ));
    }
    let scale = (content_width / page.container.width).min(0.75);
    let slice_height = content_height / scale;
    let pages = (page.container.height / slice_height).ceil().max(1.0);
    if pages > 64.0 {
        return Err(RasterError(
            crate::ui!(
                "PDF 出力のページ数が上限の64ページを超えています。",
                "PDF output exceeds the 64-page limit."
            )
            .into(),
        ));
    }

    let mut output = Vec::new();
    let surface = unsafe {
        cairo_pdf_surface_create_for_stream(
            write_pdf,
            (&mut output as *mut Vec<u8>).cast(),
            PAPER_WIDTH,
            PAPER_HEIGHT,
        )
    };
    let surface = Surface(NonNull::new(surface).ok_or_else(allocation)?);
    let context = Context::new(&surface)?;
    let cairo = context.0.as_ptr();
    for index in 0..pages as usize {
        unsafe { cairo_save(cairo) };
        context.rectangle(Rect {
            x: MARGIN,
            y: MARGIN,
            width: content_width,
            height: content_height,
        });
        unsafe {
            cairo_clip(cairo);
            cairo_translate(cairo, MARGIN, MARGIN);
            cairo_scale(cairo, scale, scale);
            cairo_translate(cairo, 0.0, -(index as f64) * slice_height);
        }
        let painted = paint_page(page, &context);
        unsafe { cairo_restore(cairo) };
        painted?;
        unsafe { cairo_show_page(cairo) };
    }
    drop(context);
    unsafe { cairo_surface_finish(surface.0.as_ptr()) };
    cairo_result(unsafe { cairo_surface_status(surface.0.as_ptr()) })?;
    drop(surface);
    Ok(output)
}

pub fn write_png(page: &LayoutPage, path: &Path) -> Result<(i32, i32), RasterError> {
    let (surface, width, height) = rendered_surface(page, 1.0)?;
    surface.write_png(path)?;
    Ok((width, height))
}

/// A viewport draws from the same immutable layout as hit-testing and search.
pub(crate) struct Frame {
    layout: Arc<LayoutPage>,
    time: std::time::Instant,
}

impl Frame {
    pub(crate) fn new(layout: Arc<LayoutPage>) -> Self {
        Self {
            layout,
            time: std::time::Instant::now(),
        }
    }

    pub(crate) fn time(&self) -> std::time::Instant {
        self.time
    }

    pub(crate) fn height(&self) -> f64 {
        self.layout.container.height
    }

    pub(crate) fn background(&self) -> Color {
        self.layout.background
    }

    /// The drawing callback must provide a live Cairo context on its UI thread.
    pub(crate) unsafe fn draw(
        &self,
        cairo: *mut c_void,
        viewport: Rect,
        scale: f64,
        scroll: [f64; 2],
    ) {
        let Some(context) = NonNull::new(unsafe { cairo_reference(cairo.cast()) }) else {
            return;
        };
        let context = Context(context, Some(self.time));
        let cairo = context.0.as_ptr();
        unsafe { cairo_save(cairo) };
        context.rectangle(viewport);
        unsafe {
            cairo_clip(cairo);
            cairo_translate(cairo, -scroll[0], -scroll[1]);
            cairo_scale(cairo, scale, scale);
        }
        if let Err(error) = paint_page(&self.layout, &context) {
            eprintln!("Hayate: {error}");
        }
        unsafe { cairo_restore(cairo) };
    }
}

/// A bounded ARGB32 snapshot of the viewport, rendered by the engine.
pub(crate) struct Tile {
    pub(crate) width: i32,
    pub(crate) height: i32,
    pub(crate) top: f64,
    pub(crate) pixels: Vec<u8>,
}

pub(crate) const MAX_TILE_PIXELS: usize = 16 * 1024 * 1024;

impl Frame {
    pub(crate) fn tile(
        &self,
        width: i32,
        height: i32,
        scale: f64,
        top: f64,
    ) -> Result<Tile, RasterError> {
        self.tile_into(width, height, scale, [0., top], Vec::new())
    }

    pub(crate) fn tile_into(
        &self,
        width: i32,
        height: i32,
        scale: f64,
        [left, top]: [f64; 2],
        mut pixels: Vec<u8>,
    ) -> Result<Tile, RasterError> {
        if width <= 0
            || height <= 0
            || (width as usize).saturating_mul(height as usize) > MAX_TILE_PIXELS
            || !(crate::desktop::dpi::page(50)..=crate::desktop::dpi::page(300)).contains(&scale)
            || !left.is_finite()
            || left < 0.0
            || !top.is_finite()
            || top < 0.0
        {
            return Err(RasterError("invalid viewport".into()));
        }
        // Paint straight into the IPC buffer. Cairo borrows the vector
        // until both context and surface are dropped, including error paths.
        // Opaque page backgrounds already reset every pixel in paint_page.
        // Translucent pages need a fresh white backing even on reused tiles.
        let size = width as usize * height as usize * 4;
        if pixels.len() != size {
            pixels = vec![0; size];
        }
        let raw = unsafe {
            cairo_image_surface_create_for_data(
                pixels.as_mut_ptr(),
                ARGB32,
                width,
                height,
                width * 4,
            )
        };
        let surface = Surface(NonNull::new(raw).ok_or_else(allocation)?);
        cairo_result(unsafe { cairo_surface_status(surface.0.as_ptr()) })?;
        let context = Context::new(&surface)?;
        let rect = Rect {
            width: f64::from(width),
            height: f64::from(height),
            ..Rect::default()
        };
        if self.layout.background.3 != 255 {
            context.color(Color(255, 255, 255, 255));
            unsafe { cairo_paint(context.0.as_ptr()) };
        }
        unsafe { self.draw(context.0.as_ptr().cast(), rect, scale, [left, top]) };
        cairo_result(unsafe { cairo_status(context.0.as_ptr()) })?;
        drop(context);
        unsafe { cairo_surface_flush(surface.0.as_ptr()) };
        drop(surface);
        Ok(Tile {
            width,
            height,
            top,
            pixels,
        })
    }
}

impl Frame {
    pub(crate) fn agent_png(
        &self,
        width: f64,
        height: f64,
        scroll: [f64; 2],
    ) -> Result<Vec<u8>, RasterError> {
        use image::ImageEncoder;
        if !width.is_finite() || !height.is_finite() || width < 1.0 || height < 1.0 {
            return Err(RasterError("invalid screenshot dimensions".into()));
        }
        let scale = (960.0 / width.max(height)).clamp(0.5, 1.0);
        let tile = self.tile_into(
            (width * scale).ceil().min(960.0) as i32,
            (height * scale).ceil().min(960.0) as i32,
            scale,
            scroll.map(|v| v * scale),
            Vec::new(),
        )?;
        let mut rgb = Vec::with_capacity(tile.pixels.len() / 4 * 3);
        for pixel in tile.pixels.chunks_exact(4) {
            let [_, red, green, blue] = u32::from_ne_bytes(pixel.try_into().unwrap()).to_be_bytes();
            rgb.extend_from_slice(&[red, green, blue]);
        }
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(
                &rgb,
                tile.width as u32,
                tile.height as u32,
                image::ExtendedColorType::Rgb8,
            )
            .map_err(|error| RasterError(error.to_string()))?;
        Ok(png)
    }
}

pub(crate) struct Thumbnail {
    pub(crate) width: i32,
    pub(crate) height: i32,
    pub(crate) rgba: Vec<u8>,
}

impl Tile {
    pub(crate) fn overlap(&self, viewport: Rect, scroll: f64) -> f64 {
        let height = (self.top + f64::from(self.height)).min(scroll + viewport.height)
            - self.top.max(scroll);
        height.max(0.0) * f64::from(self.width).min(viewport.width)
    }

    pub(crate) fn thumbnail(&self, viewport: Rect, scroll: f64) -> Option<Thumbnail> {
        let width = usize::try_from(self.width).ok()?;
        let height = usize::try_from(self.height).ok()?;
        if width == 0
            || height == 0
            || width.checked_mul(height)?.checked_mul(4)? != self.pixels.len()
            || !scroll.is_finite()
            || !self.top.is_finite()
        {
            return None;
        }
        let top = (scroll - self.top).round().max(0.0) as usize;
        let visible_width = (viewport.width as usize).min(width);
        let visible_height = (viewport.height as usize).min(height.saturating_sub(top));
        if visible_width == 0 || visible_height == 0 {
            return None;
        }
        let scale = (192.0 / visible_width as f64)
            .min(120.0 / visible_height as f64)
            .min(1.0);
        let preview_width = ((visible_width as f64 * scale).floor() as usize).max(1);
        let preview_height = ((visible_height as f64 * scale).floor() as usize).max(1);
        let mut rgba = Vec::with_capacity(preview_width * preview_height * 4);
        for y in 0..preview_height {
            let source_y = top + (2 * y + 1) * visible_height / (2 * preview_height);
            for x in 0..preview_width {
                let source_x = (2 * x + 1) * visible_width / (2 * preview_width);
                let pixel = (source_y * width + source_x) * 4;
                rgba.extend_from_slice(&crate::resources::straight_rgba(
                    &self.pixels[pixel..pixel + 4],
                ));
            }
        }
        Some(Thumbnail {
            width: preview_width as i32,
            height: preview_height as i32,
            rgba,
        })
    }

    /// Composites already-rendered pixels into GTK's draw context.
    pub(crate) unsafe fn draw(&mut self, cairo: *mut c_void, viewport: Rect, scroll: f64) {
        unsafe { self.draw_scaled(cairo, viewport, scroll, 1.0) };
    }

    pub(crate) unsafe fn draw_scaled(
        &mut self,
        cairo: *mut c_void,
        viewport: Rect,
        scroll: f64,
        ratio: f64,
    ) {
        let cairo = cairo.cast();
        let Some(count) = usize::try_from(self.width)
            .ok()
            .zip(usize::try_from(self.height).ok())
            .and_then(|(width, height)| width.checked_mul(height))
            .filter(|&count| count > 0 && count <= MAX_TILE_PIXELS)
        else {
            return;
        };
        if count * 4 != self.pixels.len() || !self.top.is_finite() || self.top < 0.0 {
            return;
        }
        let target = Rect {
            y: self.top * ratio - scroll,
            width: f64::from(self.width) * ratio,
            height: f64::from(self.height) * ratio,
            ..Rect::default()
        };
        unsafe {
            cairo_save(cairo);
            cairo_rectangle(
                cairo,
                viewport.x,
                viewport.y,
                viewport.width,
                viewport.height,
            );
            cairo_clip(cairo);
            blit_source(
                cairo,
                self.pixels.as_mut_ptr(),
                self.width,
                self.height,
                self.width * 4,
                target,
            );
            cairo_restore(cairo);
        }
    }
}

/// Paints exposed canvas pixels while a new viewport snapshot is in transit.
pub(crate) unsafe fn draw_canvas_background(cairo: *mut c_void, viewport: Rect, background: Color) {
    let Some(context) = NonNull::new(unsafe { cairo_reference(cairo.cast()) }) else {
        return;
    };
    let context = Context(context, None);
    let cairo = context.0.as_ptr();
    unsafe { cairo_save(cairo) };
    context.rectangle(viewport);
    unsafe { cairo_clip(cairo) };
    if background.3 < 255 {
        context.color(Color(255, 255, 255, 255));
        unsafe { cairo_paint(cairo) };
    }
    if background.3 != 0 {
        context.color(background);
        unsafe { cairo_paint(cairo) };
    }
    unsafe { cairo_restore(cairo) };
}

fn rendered_surface(page: &LayoutPage, scale: f64) -> Result<(Surface, i32, i32), RasterError> {
    if !page.container.width.is_finite()
        || !page.container.height.is_finite()
        || page.container.width <= 0.0
        || page.container.height <= 0.0
    {
        return Err(RasterError("invalid raster dimensions".to_owned()));
    }
    let width = (page.container.width * scale).ceil().clamp(1.0, 16384.0) as i32;
    let height = (page.container.height * scale)
        .ceil()
        .clamp(1.0, (40_000_000 / width).min(16384) as f64) as i32;
    let surface = Surface::image(width, height)?;
    let context = Context::new(&surface)?;
    unsafe { cairo_scale(context.0.as_ptr(), scale, scale) };
    paint_page(page, &context)?;
    Ok((surface, width, height))
}

fn paint_page(page: &LayoutPage, context: &Context) -> Result<(), RasterError> {
    context.color(page.background);
    unsafe { cairo_paint(context.0.as_ptr()) };
    let mut shaper = Shaper::new(context)?;
    paint_fragments(&page.fragments, 0.0, 0.0, context, &mut shaper);
    cairo_result(unsafe { cairo_status(context.0.as_ptr()) })
}

fn outside_clip(cairo: *mut CairoContext, rect: Rect) -> bool {
    let (mut left, mut top, mut right, mut bottom) = (0.0, 0.0, 0.0, 0.0);
    unsafe { cairo_clip_extents(cairo, &mut left, &mut top, &mut right, &mut bottom) };
    rect.right() <= left || rect.x >= right || rect.bottom() <= top || rect.y >= bottom
}

fn paint_fragments(fragments: &[Fragment], x: f64, y: f64, context: &Context, shaper: &mut Shaper) {
    let is_text = |fragment: &Fragment| matches!(fragment.kind, FragmentKind::Text(_));
    for group in fragments.chunk_by(|a, b| is_text(a) && is_text(b)) {
        // A later text background must not cover ink overhanging an earlier run.
        for fragment in group {
            if let FragmentKind::Text(text) = &fragment.kind
                && text.background.3 != 0
            {
                context.fill(fragment.rect.offset(x, y), text.background);
            }
        }
        for fragment in group {
            paint(fragment, x, y, context, shaper);
        }
    }
}

fn filter_group(cairo: *mut CairoContext, filters: &[crate::css::ColorFilter]) {
    if filters.is_empty() {
        return;
    }
    // The screen and PNG targets use Cairo image surfaces. Other targets can
    // return a backend-specific group without accessible pixels.
    let surface = unsafe { cairo_get_group_target(cairo) };
    unsafe { cairo_surface_flush(surface) };
    let width = unsafe { cairo_image_surface_get_width(surface) };
    let height = unsafe { cairo_image_surface_get_height(surface) };
    let stride = unsafe { cairo_image_surface_get_stride(surface) };
    let data = unsafe { cairo_image_surface_get_data(surface) };
    if width <= 0 || height <= 0 || stride / 4 < width || data.is_null() {
        return;
    }
    let matrices = filters
        .iter()
        .map(|filter| filter.matrix())
        .collect::<Vec<_>>();
    for row in 0..height as usize {
        let start = unsafe { data.add(row * stride as usize) };
        let pixels = unsafe { std::slice::from_raw_parts_mut(start.cast::<u32>(), width as usize) };
        for pixel in pixels {
            let alpha = f64::from(*pixel >> 24);
            if alpha == 0.0 {
                continue;
            }
            let mut rgb = [
                f64::from((*pixel >> 16) & 255),
                f64::from((*pixel >> 8) & 255),
                f64::from(*pixel & 255),
            ];
            for matrix in &matrices {
                rgb = matrix.map(|m| {
                    (m[0] * rgb[0] + m[1] * rgb[1] + m[2] * rgb[2] + m[3] * alpha).clamp(0.0, alpha)
                });
            }
            *pixel = (*pixel & 0xff000000)
                | ((rgb[0].round() as u32) << 16)
                | ((rgb[1].round() as u32) << 8)
                | rgb[2].round() as u32;
        }
    }
    unsafe { cairo_surface_mark_dirty(surface) };
}

fn paint(fragment: &Fragment, x: f64, y: f64, context: &Context, shaper: &mut Shaper) {
    let rect = fragment.rect.offset(x, y);
    let cairo = context.0.as_ptr();
    match &fragment.kind {
        FragmentKind::Box(style) => {
            let sampled = context.1.and_then(|time| style.sampled(time));
            let style = sampled.as_ref().unwrap_or(style);
            if style.opacity == 0.0
                || style
                    .clip_rect
                    .is_some_and(|clip| clip.width <= 0.0 || clip.height <= 0.0)
            {
                return;
            }
            if style
                .mask_image
                .as_ref()
                .is_some_and(|mask| mask.bitmap.is_none())
            {
                return;
            }
            let filtered = !style.filters.is_empty();
            let grouped = style.opacity < 1.0 || style.mask_image.is_some() || filtered;
            let transformed = !style.transform.is_empty();
            if transformed {
                let matrix = crate::layout::box_matrix(rect, style);
                let determinant = matrix.a * matrix.d - matrix.b * matrix.c;
                if determinant == 0.0 || !determinant.is_finite() {
                    return;
                }
                let matrix = Matrix {
                    xx: matrix.a,
                    yx: matrix.b,
                    xy: matrix.c,
                    yy: matrix.d,
                    x0: matrix.e,
                    y0: matrix.f,
                };
                unsafe {
                    cairo_save(cairo);
                    cairo_transform(cairo, &matrix);
                }
            }
            if let Some(clip) = style.clip_rect {
                unsafe { cairo_save(cairo) };
                context.rectangle(clip.offset(rect.x, rect.y));
                unsafe { cairo_clip(cairo) };
            }
            // Replaced elements have no painted overflow apart from their shadows.
            // Bound the filter surface to the box instead of the full page tile.
            let tight_filter = filtered
                && style.shadows.is_empty()
                && !fragment.children.is_empty()
                && fragment.children.iter().all(|child| {
                    matches!(&child.kind, FragmentKind::Image(_))
                        && child.rect.x >= 0.0
                        && child.rect.y >= 0.0
                        && child.rect.right() <= rect.width
                        && child.rect.bottom() <= rect.height
                });
            if tight_filter {
                unsafe { cairo_save(cairo) };
                context.rectangle(rect);
                unsafe { cairo_clip(cairo) };
            }
            if grouped {
                unsafe { cairo_push_group(cairo) };
            }
            paint_box(rect, style, context);
            if style.clip {
                let inner = style.overflow_clip(rect);
                unsafe { cairo_save(cairo) };
                if style.has_rounded_corners() {
                    let radii = style.clip_radii(rect, inner);
                    rounded_path(cairo, inner, radii);
                    unsafe { cairo_clip(cairo) };
                } else {
                    context.rectangle(inner);
                    unsafe { cairo_clip(cairo) };
                }
            }
            paint_fragments(&fragment.children, rect.x, rect.y, context, shaper);
            if style.clip {
                unsafe { cairo_restore(cairo) };
            }
            if let Some((track, thumb)) = style.horizontal_bar(rect) {
                context.color(if style.dark_scrollbar {
                    Color(44, 44, 44, 255)
                } else {
                    Color(238, 238, 238, 255)
                });
                context.rectangle(track);
                unsafe { cairo_fill(cairo) };
                let thumb = Rect {
                    y: thumb.y + 2.0,
                    height: (thumb.height - 4.0).max(0.0),
                    ..thumb
                };
                context.color(if style.dark_scrollbar {
                    Color(110, 110, 110, 255)
                } else {
                    Color(133, 133, 133, 255)
                });
                context.rectangle(thumb);
                unsafe { cairo_fill(cairo) };
            }
            if grouped {
                filter_group(cairo, &style.filters);
                unsafe { cairo_pop_group_to_source(cairo) };
                if let Some(mask) = &style.mask_image {
                    if style.opacity < 1.0 {
                        unsafe { cairo_push_group(cairo) };
                    }
                    unsafe {
                        cairo_save(cairo);
                        context.rectangle(rect);
                        cairo_clip(cairo);
                        background::mask(cairo, rect, mask, context);
                        cairo_restore(cairo);
                    }
                    if style.opacity < 1.0 {
                        unsafe {
                            cairo_pop_group_to_source(cairo);
                            cairo_paint_with_alpha(cairo, style.opacity);
                        }
                    }
                } else {
                    unsafe { cairo_paint_with_alpha(cairo, style.opacity) };
                }
            }
            if tight_filter {
                unsafe { cairo_restore(cairo) };
            }
            if style.clip_rect.is_some() {
                unsafe { cairo_restore(cairo) };
            }
            if transformed {
                unsafe { cairo_restore(cairo) };
            }
        }
        FragmentKind::Image(paint) => {
            if paint.visible && rect.width > 0.0 && rect.height > 0.0 && !outside_clip(cairo, rect)
            {
                let image = &paint.image;
                let natural = (f64::from(image.width), f64::from(image.height));
                let mut destination = crate::layout::fit_rect(rect, natural, paint.fit);
                destination.x += paint.position[0].resolve(rect.width - destination.width);
                destination.y += paint.position[1].resolve(rect.height - destination.height);
                let clip = matches!(
                    paint.fit,
                    crate::css::ObjectFit::Cover
                        | crate::css::ObjectFit::None
                        | crate::css::ObjectFit::ScaleDown
                );
                // The Cairo surface is only a source. It is discarded after restoring the context.
                let pixels = image.frame_pixels(context.1);
                unsafe {
                    if clip {
                        cairo_save(cairo);
                        cairo_rectangle(
                            cairo,
                            rect.x,
                            rect.y,
                            rect.width.max(0.0),
                            rect.height.max(0.0),
                        );
                        cairo_clip(cairo);
                    }
                    blit_source(
                        cairo,
                        pixels.as_ptr().cast_mut(),
                        image.pixel_width as i32,
                        image.pixel_height as i32,
                        image.pixel_width as i32 * 4,
                        destination,
                    );
                    if clip {
                        cairo_restore(cairo);
                    }
                }
                if let Some(media) = paint.media {
                    paint_media(cairo, rect, media);
                }
                if let Some(text) = &paint.caption {
                    paint_caption(cairo, rect, text, paint.media.is_some());
                }
                if let Some(media) = paint.media
                    && let Some(label) = &paint.track_label
                {
                    unsafe {
                        cairo_save(cairo);
                        let scale = (rect.width / 300.).min(rect.height / 46.).min(1.);
                        cairo_translate(cairo, rect.right(), rect.bottom());
                        cairo_scale(cairo, scale, scale);
                        cairo_set_source_rgba(cairo, 0., 0., 0., 0.8);
                        cairo_rectangle(cairo, -124., -74., 116., 24.);
                        cairo_clip(cairo);
                        cairo_paint(cairo);
                        cairo_set_source_rgba(
                            cairo,
                            1.,
                            1.,
                            1.,
                            if media.captions { 1. } else { 0.5 },
                        );
                        let layout = pango_cairo_create_layout(cairo);
                        let font = pango_font_description_new();
                        pango_font_description_set_absolute_size(font, 13. * 1024.);
                        pango_layout_set_font_description(layout, font);
                        pango_font_description_free(font);
                        pango_layout_set_text(layout, label.as_ptr().cast(), label.len() as i32);
                        cairo_move_to(cairo, -118., -71.);
                        pango_cairo_show_layout(cairo, layout);
                        g_object_unref(layout.cast());
                        cairo_restore(cairo);
                    }
                }
            }
        }
        FragmentKind::TiledBackground(image) => {
            if rect.width > 0.0 && rect.height > 0.0 && !outside_clip(cairo, rect) {
                let pixels = image.frame_pixels(context.1);
                unsafe {
                    let surface = cairo_image_surface_create_for_data(
                        pixels.as_ptr().cast_mut(),
                        0,
                        image.pixel_width as i32,
                        image.pixel_height as i32,
                        image.pixel_width as i32 * 4,
                    );
                    let sx = f64::from(image.width) / f64::from(image.pixel_width);
                    let sy = f64::from(image.height) / f64::from(image.pixel_height);
                    cairo_save(cairo);
                    cairo_translate(cairo, rect.x, rect.y);
                    cairo_scale(cairo, sx, sy);
                    cairo_set_source_surface(cairo, surface, 0.0, 0.0);
                    cairo_pattern_set_extend(cairo_get_source(cairo), 1); // CAIRO_EXTEND_REPEAT
                    cairo_rectangle(cairo, 0.0, 0.0, rect.width / sx, rect.height / sy);
                    cairo_fill(cairo);
                    cairo_restore(cairo);
                    cairo_surface_destroy(surface);
                }
            }
        }
        FragmentKind::Text(text) if text.font.size > 0.0 => {
            if text.color.3 == 0 && text.gradient.is_none() {
                return;
            }
            // Ink can extend outside the advance and the line box.
            let margin = text.font.size * 2.0;
            if outside_clip(
                cairo,
                Rect {
                    x: rect.x - margin,
                    y: rect.y - margin,
                    width: rect.width + margin * 2.0,
                    height: rect.height + margin * 2.0,
                },
            ) {
                return;
            }
            if shaper.paint_direction != Some(text.rtl) {
                let layout = shaper.layout.as_ptr();
                unsafe {
                    pango_layout_set_auto_dir(layout, 0);
                    pango_context_set_base_dir(
                        pango_layout_get_context(layout),
                        i32::from(text.rtl),
                    );
                    pango_layout_context_changed(layout);
                }
                shaper.paint_direction = Some(text.rtl);
            }
            if text.override_direction {
                let control = if text.rtl { '\u{202e}' } else { '\u{202d}' };
                shaper.configure(&text.font, &format!("{control}{}\u{202c}", text.text));
            } else {
                shaper.configure(&text.font, &text.text);
            }

            let ascent = f64::from(unsafe { pango_layout_get_baseline(shaper.layout.as_ptr()) })
                / Shaper::SCALE;
            if let Some(gradient) = &text.gradient {
                gradient_source(cairo, rect, gradient);
            } else {
                context.color(text.color);
            }
            unsafe {
                cairo_move_to(cairo, rect.x, rect.y + text.baseline - ascent);
                pango_cairo_show_layout(cairo, shaper.layout.as_ptr());
            }
            let decor = text.decoration;
            for (enabled, offset) in [
                (
                    text.underline,
                    decor
                        .offset
                        .unwrap_or_else(|| (text.font.size * 0.09).max(1.0)),
                ),
                (text.line_through, -text.font.size * 0.3),
                (decor.overline, -ascent),
            ] {
                if !enabled {
                    continue;
                }
                let thickness = decor
                    .thickness
                    .unwrap_or(text.font.size * 0.06)
                    .clamp(1., 4096.);
                let y = rect.y + text.baseline + offset;
                paint_decoration(
                    context,
                    Rect {
                        x: rect.x,
                        y,
                        width: rect.width,
                        height: thickness,
                    },
                    decor.color.unwrap_or(text.color),
                    decor.style,
                );
            }
        }
        FragmentKind::Text(_) => {}
    }
}

fn paint_decoration(context: &Context, rect: Rect, color: Color, style: crate::css::LineStyle) {
    use crate::css::LineStyle;
    let t = rect.height;
    if !rect.width.is_finite() || rect.width <= 0. {
        return;
    }
    match style {
        LineStyle::Solid => context.fill(rect, color),
        LineStyle::Double => {
            context.fill(rect, color);
            context.fill(
                Rect {
                    y: rect.y + 2. * t,
                    ..rect
                },
                color,
            );
        }
        _ => {
            let cairo = context.0.as_ptr();
            let y = rect.y + t / 2.;
            unsafe {
                cairo_save(cairo);
                context.color(color);
                cairo_set_line_width(cairo, t);
                cairo_move_to(cairo, rect.x, y);
                if matches!(style, LineStyle::Wavy) {
                    let count = (rect.width / (3. * t)).ceil().clamp(1., 4096.) as usize;
                    let step = rect.width / count as f64;
                    for n in 0..count {
                        let x = rect.x + n as f64 * step;
                        let peak = y + if n % 2 == 0 { 2. * t } else { -2. * t };
                        cairo_curve_to(
                            cairo,
                            x + step / 3.,
                            peak,
                            x + step * 2. / 3.,
                            peak,
                            x + step,
                            y,
                        );
                    }
                } else {
                    let dash = if matches!(style, LineStyle::Dotted) {
                        cairo_set_line_cap(cairo, 1);
                        [0., 2. * t]
                    } else {
                        [3. * t, 2. * t]
                    };
                    cairo_set_dash(cairo, dash.as_ptr(), 2, 0.);
                    cairo_line_to(cairo, rect.right(), y);
                }
                cairo_stroke(cairo);
                cairo_restore(cairo);
            }
        }
    }
}

fn with_image_pattern(
    layer: &crate::layout::CssImagePaint,
    dest: Rect,
    repeat: bool,
    time: Option<std::time::Instant>,
    draw: impl FnOnce(*mut c_void),
) {
    let Some(image) = &layer.bitmap else { return };
    if dest.width <= 0.0 || dest.height <= 0.0 {
        return;
    }
    let sx = f64::from(image.pixel_width) / dest.width;
    let sy = f64::from(image.pixel_height) / dest.height;
    let matrix = Matrix {
        xx: sx,
        yy: sy,
        yx: 0.0,
        xy: 0.0,
        x0: -dest.x * sx,
        y0: -dest.y * sy,
    };
    let pixels = image.frame_pixels(time);
    unsafe {
        let surface = cairo_image_surface_create_for_data(
            pixels.as_ptr().cast_mut(),
            ARGB32,
            image.pixel_width as c_int,
            image.pixel_height as c_int,
            image.pixel_width as c_int * 4,
        );
        let pattern = cairo_pattern_create_for_surface(surface);
        cairo_pattern_set_matrix(pattern, &matrix);
        // The caller clips each non-repeated axis at the tile edge.
        cairo_pattern_set_extend(pattern, if repeat { 1 } else { 3 });
        draw(pattern);
        cairo_pattern_destroy(pattern);
        cairo_surface_destroy(surface);
    }
}

unsafe fn blit_source(
    context: *mut CairoContext,
    pixels: *mut u8,
    width: i32,
    height: i32,
    stride: i32,
    rect: Rect,
) {
    unsafe {
        let bitmap = cairo_image_surface_create_for_data(pixels, ARGB32, width, height, stride);
        if bitmap.is_null() {
            return;
        }
        if cairo_surface_status(bitmap) == 0 {
            cairo_save(context);
            cairo_rectangle(context, rect.x, rect.y, rect.width, rect.height);
            cairo_clip(context);
            cairo_translate(context, rect.x, rect.y);
            cairo_scale(
                context,
                rect.width / f64::from(width),
                rect.height / f64::from(height),
            );
            cairo_set_source_surface(context, bitmap, 0.0, 0.0);
            cairo_paint(context);
            cairo_restore(context);
        }
        cairo_surface_destroy(bitmap);
    }
}

fn paint_box(rect: Rect, style: &BoxPaint, context: &Context) {
    let cairo = context.0.as_ptr();
    let radii = corner_radii(rect, style.radius);
    for shadow in style.shadows.iter().rev() {
        paint_shadow(cairo, rect, style.radius, shadow);
    }
    background::paint(rect, radii, style, context);
    border::paint(rect, radii, style, context);
}

fn paint_shadow(
    cairo: *mut CairoContext,
    rect: Rect,
    radius: [[crate::css::Length; 2]; 4],
    shadow: &crate::css::BoxShadow,
) {
    let offset_x = shadow.offset[0].resolve(rect.width);
    let offset_y = shadow.offset[1].resolve(rect.height);
    let base = Rect {
        x: rect.x + offset_x - shadow.spread,
        y: rect.y + offset_y - shadow.spread,
        width: rect.width + shadow.spread * 2.0,
        height: rect.height + shadow.spread * 2.0,
    };
    if base.width <= 0.0 || base.height <= 0.0 || shadow.color.3 == 0 {
        return;
    }
    let steps = if shadow.blur <= 0.0 {
        1
    } else {
        ((shadow.blur / 2.0).ceil() as i32).clamp(1, 16)
    };
    let alpha = f64::from(shadow.color.3) / 255.0;
    unsafe {
        cairo_save(cairo);
        if rect.width > 0.0 && rect.height > 0.0 {
            // Bound the inverse rounded clip to the largest shadow layer.
            // Otherwise Cairo builds a viewport-sized mask for every button.
            let extent = shadow.blur.max(0.0) * 0.5 + 2.0;
            let bounds = Rect {
                x: base.x - extent,
                y: base.y - extent,
                width: base.width + 2.0 * extent,
                height: base.height + 2.0 * extent,
            };
            if outside_clip(cairo, bounds) {
                cairo_restore(cairo);
                return;
            }
            cairo_rectangle(cairo, bounds.x, bounds.y, bounds.width, bounds.height);
            cairo_clip(cairo);
            rounded_path(cairo, rect, corner_radii(rect, radius));
            cairo_rectangle(cairo, bounds.x, bounds.y, bounds.width, bounds.height);
            cairo_set_fill_rule(cairo, 1); // CAIRO_FILL_RULE_EVEN_ODD
            cairo_clip(cairo);
            cairo_set_fill_rule(cairo, 0); // CAIRO_FILL_RULE_WINDING
        }
        for step in (0..steps).rev() {
            let grow = if steps == 1 {
                0.0
            } else {
                shadow.blur * 0.5 * f64::from(step) / f64::from(steps)
            };
            let layer = Rect {
                x: base.x - grow,
                y: base.y - grow,
                width: base.width + grow * 2.0,
                height: base.height + grow * 2.0,
            };
            let layer_radii = corner_radii(layer, radius);
            cairo_set_source_rgba(
                cairo,
                f64::from(shadow.color.0) / 255.0,
                f64::from(shadow.color.1) / 255.0,
                f64::from(shadow.color.2) / 255.0,
                alpha / f64::from(steps),
            );
            rounded_path(cairo, layer, layer_radii);
            cairo_fill(cairo);
        }
        cairo_restore(cairo);
    }
}

fn rounded_path(cairo: *mut CairoContext, rect: Rect, radii: [(f64, f64); 4]) {
    unsafe { cairo_new_path(cairo) };
    append_rounded_path(cairo, rect, radii);
}

fn append_rounded_path(cairo: *mut CairoContext, rect: Rect, radii: [(f64, f64); 4]) {
    const KAPPA: f64 = 0.552_284_749_830_793_6;
    let (x0, y0, x1, y1) = (rect.x, rect.y, rect.right(), rect.bottom());
    let [(tlx, tly), (trx, try_0), (brx, bry), (blx, bly)] = radii;
    unsafe {
        cairo_move_to(cairo, x0 + tlx, y0);
        cairo_line_to(cairo, x1 - trx, y0);
        cairo_curve_to(
            cairo,
            x1 - trx + KAPPA * trx,
            y0,
            x1,
            y0 + try_0 - KAPPA * try_0,
            x1,
            y0 + try_0,
        );
        cairo_line_to(cairo, x1, y1 - bry);
        cairo_curve_to(
            cairo,
            x1,
            y1 - bry + KAPPA * bry,
            x1 - brx + KAPPA * brx,
            y1,
            x1 - brx,
            y1,
        );
        cairo_line_to(cairo, x0 + blx, y1);
        cairo_curve_to(
            cairo,
            x0 + blx - KAPPA * blx,
            y1,
            x0,
            y1 - bly + KAPPA * bly,
            x0,
            y1 - bly,
        );
        cairo_line_to(cairo, x0, y0 + tly);
        cairo_curve_to(
            cairo,
            x0,
            y0 + tly - KAPPA * tly,
            x0 + tlx - KAPPA * tlx,
            y0,
            x0 + tlx,
            y0,
        );
        cairo_close_path(cairo);
    }
}

fn paint_gradient(
    cairo: *mut CairoContext,
    rect: Rect,
    radii: [(f64, f64); 4],
    rounded: bool,
    gradient: &crate::css::LinearGradient,
) {
    if !gradient_source(cairo, rect, gradient) {
        return;
    }
    unsafe {
        if rounded {
            rounded_path(cairo, rect, radii);
        } else {
            cairo_rectangle(
                cairo,
                rect.x,
                rect.y,
                rect.width.max(0.0),
                rect.height.max(0.0),
            );
        }
        cairo_fill(cairo);
    }
}

fn gradient_source(
    cairo: *mut CairoContext,
    rect: Rect,
    gradient: &crate::css::LinearGradient,
) -> bool {
    let angle = gradient.angle.to_radians();
    let (sine, cosine) = angle.sin_cos();
    let (dx, dy) = (sine, -cosine);
    let center_x = rect.x + rect.width / 2.0;
    let center_y = rect.y + rect.height / 2.0;
    let length = rect.width * dx.abs() + rect.height * dy.abs();
    unsafe {
        let pattern = cairo_pattern_create_linear(
            center_x - dx * length / 2.0,
            center_y - dy * length / 2.0,
            center_x + dx * length / 2.0,
            center_y + dy * length / 2.0,
        );
        if pattern.is_null() {
            return false;
        }
        let add_stop = |offset, rgb: [f64; 3], alpha| {
            cairo_pattern_add_color_stop_rgba(pattern, offset, rgb[0], rgb[1], rgb[2], alpha);
        };
        let channels = |color: Color| [color.0, color.1, color.2].map(|v| f64::from(v) / 255.0);
        for pair in gradient.stops.windows(2) {
            let [(left, first), (right, last)] = [pair[0], pair[1]];
            let (first_alpha, last_alpha) = (f64::from(first.3) / 255.0, f64::from(last.3) / 255.0);
            let (first_rgb, last_rgb) = (channels(first), channels(last));
            if left == right || first_alpha == last_alpha || first_rgb == last_rgb {
                add_stop(left, first_rgb, first_alpha);
                add_stop(right, last_rgb, last_alpha);
            } else if first_alpha == 0.0 || last_alpha == 0.0 {
                // The RGB of a transparent endpoint must not tint the fade.
                let rgb = if first_alpha == 0.0 {
                    last_rgb
                } else {
                    first_rgb
                };
                add_stop(left, rgb, first_alpha);
                add_stop(right, rgb, last_alpha);
            } else {
                // Cairo interpolates straight RGBA. Provide premultiplied
                // samples when both the color and opacity vary.
                for step in 0..=16 {
                    let at = f64::from(step) / 16.0;
                    let alpha = first_alpha * (1.0 - at) + last_alpha * at;
                    let rgb = std::array::from_fn(|i| {
                        (first_rgb[i] * first_alpha * (1.0 - at) + last_rgb[i] * last_alpha * at)
                            / alpha
                    });
                    add_stop(left + (right - left) * at, rgb, alpha);
                }
            }
        }
        cairo_set_source(cairo, pattern);
        cairo_pattern_destroy(pattern);
    }
    true
}

#[cfg(test)]
mod viewport_tests {
    use super::*;

    #[test]
    fn backgrounds_keep_per_layer_origin_clip_size_repeat_and_order() {
        let doc = crate::html::parse(
            r#"<!doctype html><style>
          body{margin:0;background:white}
          div{width:40px;height:30px;padding:5px;border:5px solid transparent;
              background:linear-gradient(red,red) right 4px top 2px / 8px 8px no-repeat content-box,
                         linear-gradient(blue,blue) top left / 6px 4px repeat-x padding-box,
                         lime content-box}
        </style><div></div>"#,
        );
        let viewport = crate::css::Viewport {
            width: 80.,
            height: 60.,
        };
        let page = crate::layout::layout(&doc, viewport, &mut RasterMeasurer::new().unwrap());
        let tile = Frame::new(Arc::new(page)).tile(80, 60, 1., 0.).unwrap();
        let pixel = |x: usize, y: usize| {
            let index = (y * 80 + x) * 4;
            u32::from_ne_bytes(tile.pixels[index..index + 4].try_into().unwrap())
        };
        assert_eq!(pixel(3, 3), 0xffffffff);
        assert_eq!(pixel(38, 7), 0xff0000ff);
        assert_eq!(pixel(7, 13), 0xffffffff);
        assert_eq!(pixel(10, 15), 0xff00ff00);
        assert_eq!(pixel(40, 15), 0xffff0000);
        assert_eq!(pixel(47, 15), 0xff00ff00);
    }

    #[test]
    fn offset_shadow_outside_the_box_survives_tight_clipping() {
        let document = crate::html::parse(
            r#"<style>body {margin:0;background:white}
            div {width:30px;height:24px;border-radius:8px;
            box-shadow:18px 6px 10px 2px black}</style><div></div>"#,
        );
        let viewport = crate::css::Viewport {
            width: 100.0,
            height: 80.0,
        };
        let mut measure = RasterMeasurer::new().unwrap();
        let layout = crate::layout::layout(&document, viewport, &mut measure);
        let tile = Frame::new(Arc::new(layout)).tile(100, 80, 1., 0.).unwrap();
        let pixel = |x: usize, y: usize| tile.pixels[(y * 100 + x) * 4];
        assert_eq!(pixel(22, 12), 255);
        assert!(pixel(40, 16) < pixel(52, 16));
        assert!(pixel(52, 16) < 255);
        assert_eq!(pixel(60, 16), 255);
    }

    #[test]
    fn rounded_replaced_content_and_pointer_hits_respect_the_content_edge() {
        let doc = crate::html::parse(
            r#"<!doctype html><style>
            body{margin:0;background:white}
            img{display:block;width:64px;height:64px;object-fit:cover;
                padding:6px;border:2px solid blue;border-radius:50%;background:lime}
            #square{border-radius:0}
        </style><img id=avatar><img id=square>"#,
        );
        let avatar = doc.element_by_id("avatar").unwrap();
        let square = doc.element_by_id("square").unwrap();
        let mut image = crate::resources::RasterImage::transparent(96, 64).unwrap();
        for pixel in image.pixels.chunks_exact_mut(4) {
            pixel.copy_from_slice(&0xffff0000u32.to_ne_bytes());
        }
        let image = Arc::new(image);
        let mut resources = crate::resources::Resources::default();
        resources.images.insert(avatar, Arc::clone(&image));
        resources.images.insert(square, image);
        let viewport = crate::css::Viewport {
            width: 100.,
            height: 180.,
        };
        let page = crate::layout::layout_with_resources(
            &doc,
            &resources,
            viewport,
            &mut RasterMeasurer::new().unwrap(),
        );
        assert_ne!(page.node_at(3., 3.), Some(avatar));
        assert_eq!(page.node_at(40., 6.), Some(avatar));
        assert_eq!(page.node_at(40., 40.), Some(avatar));
        assert_eq!(page.node_at(3., 83.), Some(square));
        let tile = Frame::new(Arc::new(page)).tile(100, 180, 1., 0.).unwrap();
        let pixel = |x: usize, y: usize| {
            let index = (100 * y + x) * 4;
            u32::from_ne_bytes(tile.pixels[index..index + 4].try_into().unwrap())
        };
        assert_eq!(pixel(3, 3), 0xffffffff);
        assert_eq!(pixel(15, 15), 0xff00ff00);
        assert_eq!(pixel(40, 40), 0xffff0000);
        assert_eq!(pixel(15, 95), 0xffff0000);
    }

    #[test]
    fn text_decoration_uses_its_own_color_and_line_style() {
        let mut measure = RasterMeasurer::new().unwrap();
        let mut patterns = std::collections::HashSet::new();
        for style in ["solid", "double", "dotted", "dashed", "wavy"] {
            let document = crate::html::parse(&format!(
                "<style>body {{color:black;background:white;text-decoration:underline red 2px {style};text-underline-offset:3px}}</style><body>Decoration</body>"
            ));
            let viewport = crate::css::Viewport {
                width: 160.,
                height: 64.,
            };
            let page = crate::layout::layout(&document, viewport, &mut measure);
            let tile = Frame::new(Arc::new(page)).tile(160, 64, 1., 0.).unwrap();
            let red = tile
                .pixels
                .chunks_exact(4)
                .enumerate()
                .filter_map(|(i, p)| {
                    let pixel = u32::from_ne_bytes(p.try_into().unwrap());
                    ((pixel >> 16 & 255) > (pixel & 255)).then_some(i)
                })
                .collect::<Vec<_>>();
            assert!(!red.is_empty(), "{style}");
            assert!(patterns.insert(red), "{style}");
        }
    }

    #[test]
    fn transparent_sides_preserve_the_curved_border_ring() {
        let document = crate::html::parse(
            r#"<style>body {margin:0;background:white}
            div {width:24px;height:24px;border:6px solid blue;border-radius:50%;
            border-bottom-color:transparent;border-left-color:transparent}</style><div></div>"#,
        );
        let viewport = crate::css::Viewport {
            width: 50.0,
            height: 50.0,
        };
        let mut measure = RasterMeasurer::new().unwrap();
        let page = crate::layout::layout(&document, viewport, &mut measure);
        let tile = Frame::new(Arc::new(page)).tile(50, 50, 1.0, 0.0).unwrap();
        let pixel = |x: usize, y: usize| {
            let index = (y * tile.width as usize + x) * 4;
            u32::from_ne_bytes(tile.pixels[index..index + 4].try_into().unwrap())
        };
        assert_eq!(pixel(34, 1), 0xffffffff);
        assert_eq!(pixel(30, 9), 0xff0000ff);
        assert_eq!(pixel(28, 8), 0xff0000ff);
        assert_eq!(pixel(17, 17), 0xffffffff);
        assert_eq!(pixel(3, 18), 0xffffffff);
    }

    #[test]
    fn reused_pixels_are_reset_at_every_background_opacity() {
        let document = crate::html::parse("<!doctype html><body></body>");
        let viewport = crate::css::Viewport {
            width: 49.0,
            height: 37.0,
        };
        let mut measure = RasterMeasurer::new().unwrap();
        for alpha in [0, 128, 255] {
            let mut page = crate::layout::layout(&document, viewport, &mut measure);
            page.background = Color(30, 60, 90, alpha);
            let frame = Frame::new(Arc::new(page));
            let fresh = frame.tile(49, 37, 1.25, 3.5).unwrap();
            let dirty = vec![0xaa; fresh.pixels.len()];
            let reused = frame.tile_into(49, 37, 1.25, [0., 3.5], dirty).unwrap();
            assert_eq!(fresh.pixels, reused.pixels);
            assert!(
                reused
                    .pixels
                    .chunks_exact(4)
                    .all(|pixel| { u32::from_ne_bytes(pixel.try_into().unwrap()) >> 24 == 255 })
            );
        }
    }

    #[test]
    fn dark_gradient_and_filtered_images_keep_the_expected_pixel_colors() {
        let document = crate::html::parse(
            r#"<!doctype html><style>
                body { margin: 0; background: #101418 }
                div { height: 20px; background: linear-gradient(rgba(255,255,255,0), #101418) }
                svg { display: block; filter: brightness(0) invert(1) }
            </style><div></div><svg width="20" height="20"><rect width="20" height="20" fill="red"/></svg>"#,
        );
        let viewport = crate::css::Viewport {
            width: 80.0,
            height: 50.0,
        };
        let mut measure = RasterMeasurer::new().unwrap();
        let page = crate::layout::layout(&document, viewport, &mut measure);
        let frame = Frame::new(Arc::new(page));
        let tile = frame.tile(80, 50, 1.0, 0.0).unwrap();
        let dirty = vec![0x88; 80 * 50 * 4];
        let ptr = dirty.as_ptr();
        let recycled = frame.tile_into(80, 50, 1.0, [0., 0.], dirty).unwrap();
        assert_eq!(recycled.pixels.as_ptr(), ptr);
        assert_eq!(recycled.pixels, tile.pixels);
        let pixel = |x: usize, y: usize| {
            let index = (y * tile.width as usize + x) * 4;
            u32::from_ne_bytes(tile.pixels[index..index + 4].try_into().unwrap())
        };
        for (actual, expected) in pixel(10, 10)
            .to_be_bytes()
            .into_iter()
            .zip([255u8, 16, 20, 24])
        {
            assert!(actual.abs_diff(expected) <= 1, "{actual} vs {expected}");
        }
        assert_eq!(pixel(10, 30), 0xffffffff);
    }

    #[test]
    fn pdf_export_paints_multiple_a4_pages() {
        let document = crate::html::parse(
            "<p>First page</p><div style='height:1350px'></div><p>Last page</p>",
        );
        let viewport = crate::css::Viewport {
            width: 718.0,
            height: 1048.0,
        };
        let mut measurer = RasterMeasurer::new().unwrap();
        let layout = crate::layout::layout(&document, viewport, &mut measurer);
        let exported = page_pdf(&layout).unwrap();
        assert!(exported.starts_with(b"%PDF-"));
        let document = hayro::hayro_syntax::Pdf::new(exported).unwrap();
        assert_eq!(document.pages().len(), 2);
    }

    #[test]
    fn document_font_aliases_shape_and_do_not_reuse_system_metric_cache_entries() {
        crate::fonts::initialize();
        let data = std::fs::read("packaging/fonts/NotoSansJP-Regular.otf").unwrap();
        let file = crate::fonts::FontFile::new(
            crate::fonts::FontFace {
                family: "Private Downloaded Face".into(),
                weight: (400.0, 400.0),
                italic: false,
                ranges: vec![],
            },
            &data,
        )
        .unwrap();
        let fonts = crate::fonts::WebFonts::new(vec![file]).unwrap();
        let mut font = crate::css::ComputedStyle::default().font;
        font.family = "Private Downloaded Face".into();
        font.size = 13.25;
        let mut measure = RasterMeasurer::new().unwrap();
        let fallback = measure.measure(&font, "iiiiWWWW 日本語").advance;
        assert!(measure.shaper.font_map.is_none());
        font.web_context = Some(fonts.id);
        let downloaded = measure.measure(&font, "iiiiWWWW 日本語").advance;
        assert!(measure.shaper.font_map.is_some());
        assert_eq!(
            unsafe { pango_layout_get_unknown_glyphs_count(measure.shaper.layout.as_ptr()) },
            0
        );
        let mut named = font.clone();
        named.family = "Noto Sans JP".into();
        named.web_context = None;
        assert_eq!(
            downloaded,
            measure.measure(&named, "iiiiWWWW 日本語").advance
        );
        font.web_context = None;
        assert_eq!(fallback, measure.measure(&font, "iiiiWWWW 日本語").advance);
        assert_eq!(measure.metrics_cache.len(), 3);
        // The same context switch also preserves the fractional canvas path.
        font.web_context = Some(fonts.id);
        let width = canvas_text_metrics(&font, "iii", false, 0.0, 0.0)
            .unwrap()
            .width;
        let expected = canvas_text_metrics(&named, "iii", false, 0.0, 0.0)
            .unwrap()
            .width;
        assert!((width - expected).abs() < 0.01);
        assert!(width.fract().abs() > 0.01);
    }

    #[test]
    fn singular_transforms_leave_other_fragments_paintable() {
        let document = crate::html::parse(
            "<style>body {margin:0} div {width:20px;height:20px} \
             #hidden {transform:scale(0);background:red} #visible {background:lime}</style>\
             <div id=hidden></div><div id=visible></div>",
        );
        let viewport = crate::css::Viewport {
            width: 40.0,
            height: 50.0,
        };
        let mut measure = RasterMeasurer::new().unwrap();
        let page = crate::layout::layout(&document, viewport, &mut measure);
        let scratch = tempfile::tempdir().unwrap();
        let path = scratch.path().join("singular-transform.png");
        write_png(&page, &path).unwrap();
        let image = image::open(path).unwrap().into_rgb8();
        assert_eq!(image.get_pixel(10, 30).0, [0, 255, 0]);
        assert_ne!(image.get_pixel(10, 10).0, [255, 0, 0]);
    }

    #[test]
    fn shapes_simplified_and_traditional_chinese_using_document_language() {
        crate::fonts::initialize();
        let document = crate::html::parse(
            r#"<html lang="zh-CN"><p>中华人民共和国，简体中文</p>
            <p lang="zh-Hant-HK">香港特別行政區，繁體中文</p>"#,
        );
        let mut measure = RasterMeasurer::new().unwrap();
        let page = crate::layout::layout(&document, crate::css::Viewport::default(), &mut measure);
        let surface = Surface::image(100, 100).unwrap();
        let context = Context::new(&surface).unwrap();
        let mut shaper = Shaper::new(&context).unwrap();
        let mut languages = std::collections::HashSet::new();
        for (_, fragment) in page.fragments() {
            if let FragmentKind::Text(text) = &fragment.kind {
                let language = text.font.language.as_deref().unwrap();
                languages.insert(language);
                shaper.configure(&text.font, &text.text);
                assert_eq!(
                    unsafe { pango_layout_get_unknown_glyphs_count(shaper.layout.as_ptr()) },
                    0,
                    "{}",
                    text.text
                );
            }
        }
        assert_eq!(
            languages,
            std::collections::HashSet::from(["zh-cn", "zh-hant-hk"])
        );
    }

    #[test]
    fn uncovered_scroll_pixels_use_the_document_background() {
        let document = crate::html::parse(
            "<style>body {margin:0;background:rgba(20,40,60,.5)} div {height:200px;background:#078540}</style><div></div>",
        );
        let viewport = crate::css::Viewport {
            width: 50.0,
            height: 80.0,
        };
        let mut measure = RasterMeasurer::new().unwrap();
        let frame = Frame::new(Arc::new(crate::layout::layout(
            &document,
            viewport,
            &mut measure,
        )));
        let mut tile = frame.tile(50, 80, 1.0, 0.0).unwrap();
        let surface = Surface::image(50, 80).unwrap();
        let context = Context::new(&surface).unwrap();
        let rect = Rect {
            width: 50.0,
            height: 80.0,
            ..Rect::default()
        };
        unsafe {
            draw_canvas_background(context.0.as_ptr().cast(), rect, frame.background());
            tile.draw(context.0.as_ptr().cast(), rect, 60.0);
        }
        let scratch = tempfile::tempdir().unwrap();
        let path = scratch.path().join("scroll.png");
        surface.write_png(&path).unwrap();
        let image = image::open(path).unwrap().into_rgb8();
        assert_eq!(image.get_pixel(10, 10).0, [7, 133, 64]);
        let uncovered = image.get_pixel(10, 70).0;
        assert!((137..=138).contains(&uncovered[0]));
        assert!((147..=148).contains(&uncovered[1]));
        assert!((157..=158).contains(&uncovered[2]));
    }

    #[test]
    fn draws_a_deep_scroll_offset_without_painting_outside_the_viewport() {
        let document = crate::html::parse(
            r#"<style>body {margin:0} #space {height:60000px} #end {height:400px;background:#078540}</style>
            <div id=space></div><div id=end></div>"#,
        );
        let viewport = crate::css::Viewport {
            width: 300.0,
            height: 150.0,
        };
        let mut measure = RasterMeasurer::new().unwrap();
        let page = Arc::new(crate::layout::layout(&document, viewport, &mut measure));
        let end = document.element_by_id("end").unwrap();
        assert_eq!(page.node_at(10.0, 60_050.0), Some(end));
        let frame = Frame::new(page);
        assert!(frame.height() >= 60_400.0);
        let surface = Surface::image(300, 210).unwrap();
        let context = Context::new(&surface).unwrap();
        context.color(Color(220, 40, 80, 255));
        unsafe {
            cairo_paint(context.0.as_ptr());
            cairo_translate(context.0.as_ptr(), 0.0, 40.0);
            frame.draw(
                context.0.as_ptr().cast(),
                Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 300.0,
                    height: 150.0,
                },
                1.0,
                [0., 60_050.0],
            );
        }
        let scratch = tempfile::tempdir().unwrap();
        let png = scratch.path().join("viewport.png");
        surface.write_png(&png).unwrap();
        let image = image::open(png).unwrap().into_rgb8();
        assert_eq!(image.get_pixel(10, 20).0, [220, 40, 80]);
        assert_eq!(image.get_pixel(10, 50).0, [7, 133, 64]);
        assert_eq!(image.get_pixel(10, 195).0, [220, 40, 80]);
    }
}

#[cfg_attr(
    not(windows),
    link(name = "libpangoft2-1.0.so.0", kind = "dylib", modifiers = "+verbatim")
)]
#[cfg_attr(windows, link(name = "libpangoft2-1.0-0", kind = "raw-dylib"))]
unsafe extern "C" {
    fn pango_fc_font_map_config_changed(map: *mut c_void);
    fn pango_fc_font_map_set_config(map: *mut c_void, config: *mut c_void);
}

#[cfg(test)]
mod thumbnail_tests {
    use super::*;

    #[test]
    fn thumbnail_uses_visible_rows_and_converts_cairo_pixels() {
        let tile = Tile {
            width: 1,
            height: 3,
            top: 4.0,
            pixels: [0xff000000_u32, 0x80800000, 0xff000000]
                .into_iter()
                .flat_map(u32::to_ne_bytes)
                .collect(),
        };
        let preview = tile
            .thumbnail(
                Rect {
                    width: 1.0,
                    height: 1.0,
                    ..Rect::default()
                },
                5.0,
            )
            .unwrap();
        assert_eq!((preview.width, preview.height), (1, 1));
        assert_eq!(preview.rgba, [255, 0, 0, 128]);
    }
}

// Paint only on the desktop canvas. The page and its scripts never receive OS pointer events.
pub(crate) unsafe fn draw_agent_cursor(context: *mut c_void, x: f64, y: f64) {
    let cr = context.cast::<CairoContext>();
    unsafe {
        cairo_save(cr);
        cairo_set_source_rgba(cr, 0.18, 0.38, 1., 0.21);
        cairo_arc(cr, x, y, 20., 0., std::f64::consts::TAU);
        cairo_fill(cr);
        for outline in [true, false] {
            cairo_move_to(cr, x, y);
            for (dx, dy) in [(7., 30.), (13., 21.), (25., 20.)] {
                cairo_line_to(cr, x + dx, y + dy);
            }
            cairo_close_path(cr);
            if outline {
                cairo_set_line_width(cr, 3.);
                cairo_set_source_rgba(cr, 1., 1., 1., 1.);
                cairo_stroke(cr);
            } else {
                cairo_set_source_rgba(cr, 0.20, 0.31, 0.98, 1.);
                cairo_fill(cr);
            }
        }
        cairo_restore(cr);
    }
}

fn paint_media(c: *mut CairoContext, rect: Rect, state: crate::html::MediaState) {
    let scale = (rect.width / 300.0).min(rect.height / 46.0).min(1.0);
    if scale <= 0.0 {
        return;
    }
    let w = rect.width / scale;
    let clock = |value: f64| {
        if !value.is_finite() {
            return "--:--".to_string();
        }
        let seconds = value as u64;
        format!("{}:{:02}", seconds / 60, seconds % 60)
    };
    unsafe {
        cairo_save(c);
        cairo_translate(c, rect.x, rect.bottom() - 46.0 * scale);
        cairo_scale(c, scale, scale);
        cairo_rectangle(c, 0., 0., w, 46.);
        cairo_clip(c);
        let white = || cairo_set_source_rgba(c, 0.95, 0.97, 1., 1.);
        let bar = |x, y, width, height| {
            cairo_rectangle(c, x, y, width, height);
            cairo_fill(c);
        };
        let slider = |x: f64, y: f64, length: f64, fraction: f64| {
            let fill = length * fraction.clamp(0., 1.);
            cairo_set_source_rgba(c, 0.36, 0.39, 0.44, 1.);
            bar(x, y - 1.5, length, 3.);
            cairo_set_source_rgba(c, 0.27, 0.78, 1., 1.);
            bar(x, y - 1.5, fill, 3.);
            white();
            cairo_arc(c, x + fill, y, 4., 0., std::f64::consts::TAU);
            cairo_fill(c);
        };
        cairo_set_source_rgba(c, 0.045, 0.055, 0.08, 0.9);
        bar(0., 0., w, 46.);
        if state.duration.is_infinite() {
            white();
        } else {
            slider(
                12.,
                8.,
                w - 24.,
                if state.duration > 0. {
                    state.time / state.duration
                } else {
                    0.
                },
            );
        }
        if state.playing {
            bar(14., 22., 4., 14.);
            bar(22., 22., 4., 14.);
        } else {
            cairo_move_to(c, 15., 21.);
            cairo_line_to(c, 27., 29.);
            cairo_line_to(c, 15., 37.);
            cairo_fill(c);
        }
        let label = |x, text: String| {
            cairo_set_font_size(c, 12.);
            cairo_move_to(c, x, 33.);
            cairo_show_text(c, CString::new(text).unwrap().as_ptr());
        };
        label(
            39.,
            if state.failed {
                "Unavailable".into()
            } else if state.duration.is_infinite() {
                format!("LIVE  {}", clock(state.time))
            } else {
                format!("{} / {}", clock(state.time), clock(state.duration))
            },
        );
        let v = w - 148.;
        bar(v, 26., 5., 7.);
        cairo_move_to(c, v + 4., 26.);
        cairo_line_to(c, v + 10., 22.);
        cairo_line_to(c, v + 10., 37.);
        cairo_line_to(c, v + 4., 33.);
        cairo_fill(c);
        if state.muted || state.volume == 0. {
            label(v + 12., "x".into());
        } else {
            cairo_set_line_width(c, 1.6);
            cairo_arc(c, v + 9., 29.5, 7., -0.9, 0.9);
            cairo_stroke(c);
        }
        slider(
            w - 121.,
            29.,
            49.,
            if state.muted { 0. } else { state.volume },
        );
        label(w - 61., format!("{}x", state.rate));
        for (x, dx) in [(w - 23., 5.), (w - 9., -5.)] {
            for (y, dy) in [(23., 5.), (35., -5.)] {
                cairo_move_to(c, x + dx, y);
                cairo_line_to(c, x, y);
                cairo_line_to(c, x, y + dy);
                cairo_set_line_width(c, 1.8);
                cairo_stroke(c);
            }
        }
        cairo_restore(c);
    }
}

fn paint_caption(c: *mut CairoContext, rect: Rect, text: &str, controls: bool) {
    if rect.width < 80. || rect.height < 40. {
        return;
    }
    unsafe {
        cairo_save(c);
        cairo_rectangle(c, rect.x, rect.y, rect.width, rect.height);
        cairo_clip(c);
        let layout = pango_cairo_create_layout(c);
        let font = pango_font_description_new();
        pango_font_description_set_absolute_size(font, (rect.height / 18.).clamp(14., 40.) * 1024.);
        pango_layout_set_font_description(layout, font);
        pango_font_description_free(font);
        pango_layout_set_width(layout, (rect.width * 0.76 * 1024.) as i32);
        pango_layout_set_alignment(layout, 1);
        pango_layout_set_text(layout, text.as_ptr().cast(), text.len() as i32);
        let mut h = 0;
        pango_layout_get_size(layout, std::ptr::null_mut(), &mut h);
        let height = f64::from(h) / 1024.;
        let top = rect.bottom() - height - if controls { 80. } else { 10. };
        cairo_set_source_rgba(c, 0., 0., 0., 0.75);
        cairo_rectangle(
            c,
            rect.x + rect.width * 0.12 - 5.,
            top - 3.,
            rect.width * 0.76 + 10.,
            height + 6.,
        );
        cairo_fill(c);
        cairo_set_source_rgba(c, 1., 1., 1., 1.);
        cairo_move_to(c, rect.x + rect.width * 0.12, top);
        pango_cairo_show_layout(c, layout);
        g_object_unref(layout.cast());
        cairo_restore(c);
    }
}
