//! Google Material Symbols Outlined, bundled under Apache 2.0.
//! https://github.com/google/material-design-icons/tree/10ecc14790612ca8fd164e3f4ffe9c16fc50d5b7/symbols/web

use std::{
    ffi::{CStr, c_int, c_void},
    mem::MaybeUninit,
};

use resvg::{tiny_skia, usvg};

use super::gtk::*;
use crate::layout::Rect;

const MASK_SIZE: usize = 48;
type Mask = [u8; MASK_SIZE * MASK_SIZE];

#[derive(Clone, Copy)]
pub(super) enum Icon {
    Add,
    Agent,
    Back,
    Bookmark,
    BookmarkAdded,
    BookmarkFilled,
    Bookmarks,
    ChevronRight,
    Close,
    Delete,
    Download,
    Extension,
    Find,
    Forward,
    Fullscreen,
    History,
    Info,
    Install,
    Link,
    Lock,
    LockOpen,
    Logout,
    More,
    Next,
    Previous,
    Refresh,
    Remove,
    Search,
    SendUp,
    Stop,
    Compose,
    Settings,
    Tab,
    Home,
    Workspaces,
    Split,
    SplitActive,
}

impl Icon {
    fn svg(self) -> &'static str {
        match self {
            Self::Agent => include_str!("../assets/agent.svg"),
            Self::Add => include_str!("../assets/material-symbols/add.svg"),
            Self::Back => include_str!("../assets/material-symbols/arrow_back.svg"),
            Self::Bookmark => include_str!("../assets/material-symbols/bookmark.svg"),
            Self::BookmarkAdded => include_str!("../assets/material-symbols/bookmark_added.svg"),
            Self::BookmarkFilled => include_str!("../assets/material-symbols/bookmark_filled.svg"),
            Self::Bookmarks => include_str!("../assets/material-symbols/bookmarks.svg"),
            Self::ChevronRight => include_str!("../assets/material-symbols/chevron_right.svg"),
            Self::Close => include_str!("../assets/material-symbols/close.svg"),
            Self::Delete => include_str!("../assets/material-symbols/delete.svg"),
            Self::Download => include_str!("../assets/material-symbols/download.svg"),
            Self::Extension => include_str!("../assets/material-symbols/extension.svg"),
            Self::Find => include_str!("../assets/material-symbols/find_in_page.svg"),
            Self::Forward => include_str!("../assets/material-symbols/arrow_forward.svg"),
            Self::Fullscreen => include_str!("../assets/material-symbols/fullscreen.svg"),
            Self::History => include_str!("../assets/material-symbols/history.svg"),
            Self::Info => include_str!("../assets/info.svg"),
            Self::Install => include_str!("../assets/material-symbols/install_desktop.svg"),
            Self::Link => include_str!("../assets/material-symbols/link.svg"),
            Self::Lock => include_str!("../assets/material-symbols/lock.svg"),
            Self::LockOpen => include_str!("../assets/material-symbols/lock_open.svg"),
            Self::Logout => include_str!("../assets/material-symbols/logout.svg"),
            Self::More => include_str!("../assets/material-symbols/more_vert.svg"),
            Self::Next => include_str!("../assets/material-symbols/keyboard_arrow_down.svg"),
            Self::Previous => include_str!("../assets/material-symbols/keyboard_arrow_up.svg"),
            Self::Refresh => include_str!("../assets/material-symbols/refresh.svg"),
            Self::Remove => include_str!("../assets/material-symbols/remove.svg"),
            Self::Home => {
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><path fill="none" stroke="black" stroke-width="2" stroke-linejoin="round" d="M4 10l8-7 8 7v10h-6v-6h-4v6H4Z"/></svg>"#
            }
            Self::Workspaces => include_str!("../assets/workspaces.svg"),
            Self::Split => include_str!("../assets/split.svg"),
            Self::SplitActive => {
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><path d="M4 4h7v16H4a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2ZM13 4h7a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2h-7Z"/></svg>"#
            }
            Self::Compose => {
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M12 5H6a3 3 0 0 0-3 3v10a3 3 0 0 0 3 3h10a3 3 0 0 0 3-3v-6M18 3a2.12 2.12 0 0 1 3 3l-10 10-4 1 1-4Z" fill="none" stroke="black" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.8"/></svg>"#
            }
            Self::Stop => {
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="5" y="5" width="14" height="14" rx="2" fill="black"/></svg>"#
            }
            Self::SendUp => {
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M12 20V4M5 11l7-7 7 7" fill="none" stroke="black" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"/></svg>"#
            }
            Self::Search => include_str!("../assets/material-symbols/search.svg"),
            Self::Settings => include_str!("../assets/material-symbols/settings.svg"),
            Self::Tab => include_str!("../assets/material-symbols/tab.svg"),
        }
    }

    pub(super) unsafe fn button(self, description: &CStr) -> *mut Widget {
        unsafe {
            let button = gtk_button_new();
            self.set_button(button, description);
            button
        }
    }

    pub(super) unsafe fn set_button(self, button: *mut Widget, description: &CStr) {
        let size = if matches!(self, Self::Close | Self::Delete) {
            16
        } else {
            20
        };
        unsafe {
            let previous = gtk_bin_get_child(button);
            if !previous.is_null() {
                gtk_widget_destroy(previous);
            }
            let image = self.image(size);
            gtk_container_add(button, image);
            gtk_widget_show_all(image);
            gtk_widget_set_tooltip_text(button, description.as_ptr());
            atk_object_set_name(gtk_widget_get_accessible(button), description.as_ptr());
        }
    }

    pub(super) unsafe fn image(self, size: c_int) -> *mut Widget {
        // Render the bundled SVG at twice its original size for high-DPI displays.
        let tree = usvg::Tree::from_str(self.svg(), &usvg::Options::default())
            .expect("bundled Material Symbol");
        let mut pixmap =
            tiny_skia::Pixmap::new(MASK_SIZE as u32, MASK_SIZE as u32).expect("small icon pixmap");
        resvg::render(
            &tree,
            tiny_skia::Transform::from_scale(2.0, 2.0),
            &mut pixmap.as_mut(),
        );
        let mask: Box<Mask> = Box::new(std::array::from_fn(|i| pixmap.data()[i * 4 + 3]));
        unsafe {
            let image = gtk_drawing_area_new();
            gtk_widget_set_has_window(image, 0);
            let size = super::dpi::px(size);
            gtk_widget_set_size_request(image, size, size);
            gtk_widget_set_halign(image, ALIGN_CENTER);
            gtk_widget_set_valign(image, ALIGN_CENTER);
            g_signal_connect_data(
                image,
                c"draw".as_ptr(),
                draw as *const c_void,
                Box::into_raw(mask).cast(),
                Some(drop_mask),
                0,
            );
            image
        }
    }
}

unsafe extern "C" fn draw(widget: *mut Widget, cairo: *mut c_void, data: *mut c_void) -> c_int {
    unsafe {
        let button = gtk_widget_get_parent(widget);
        let mut color = MaybeUninit::uninit();
        gtk_style_context_get_color(
            gtk_widget_get_style_context(button),
            gtk_widget_get_state_flags(button),
            color.as_mut_ptr(),
        );
        let GdkRgba {
            red,
            green,
            blue,
            alpha,
        } = color.assume_init();
        let rect = Rect {
            x: 0.0,
            y: 0.0,
            width: f64::from(gtk_widget_get_allocated_width(widget)),
            height: f64::from(gtk_widget_get_allocated_height(widget)),
        };
        crate::raster::draw_symbol(
            cairo,
            &*data.cast::<Mask>(),
            MASK_SIZE as c_int,
            rect,
            [red, green, blue, alpha],
        );
    }
    0
}

unsafe extern "C" fn drop_mask(data: *mut c_void, _: *mut c_void) {
    unsafe { drop(Box::from_raw(data.cast::<Mask>())) };
}
