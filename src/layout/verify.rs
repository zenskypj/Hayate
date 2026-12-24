//! `KAZE_LAYOUT_VERIFY=1` lays every page out a second time without anything
//! kept from earlier layouts, and stops at the first difference.
use std::sync::{Arc, OnceLock};

use super::{Fragment, FragmentKind, LayoutPage};

pub(super) fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("KAZE_LAYOUT_VERIFY").is_some())
}

fn describe(fragment: &Fragment) -> String {
    let kind = match &fragment.kind {
        // Pixels are compared separately. Printing them would hide the rest.
        FragmentKind::Image(image) => format!(
            "Image {:?} {:?} {:?} {:?} {:?} {} {} {}x{}",
            image.caption,
            image.track_label,
            image.media,
            image.fit,
            image.position,
            image.visible,
            image.selectable,
            image.image.width,
            image.image.height
        ),
        FragmentKind::TiledBackground(image) => format!("Tiled {}x{}", image.width, image.height),
        FragmentKind::Box(paint) if paint.animation.is_some() => {
            // The epoch of a painted animation is the time of its layout.
            let mut paint = paint.clone();
            paint.animation = None;
            format!("animated {paint:?}")
        }
        kind => format!("{kind:?}"),
    };
    format!(
        "node={:?} events={} cursor={:?} rect={:?} children={} {kind}",
        fragment.node,
        fragment.pointer_events,
        fragment.cursor,
        fragment.rect,
        fragment.children.len()
    )
}

fn same_pixels(a: &Fragment, b: &Fragment) -> bool {
    match (&a.kind, &b.kind) {
        (FragmentKind::Image(a), FragmentKind::Image(b)) => {
            Arc::ptr_eq(&a.image, &b.image) || a.image.pixels == b.image.pixels
        }
        (FragmentKind::TiledBackground(a), FragmentKind::TiledBackground(b)) => Arc::ptr_eq(a, b),
        _ => true,
    }
}

/// The first difference in tree order, with the fragments that contain it.
pub(super) fn difference(kept: &LayoutPage, fresh: &LayoutPage) -> Option<String> {
    let page = |page: &LayoutPage| {
        // Generated boxes are numbered in the order they first appeared.
        let mut tracks: Vec<_> = page
            .grid_tracks
            .iter()
            .filter(|(node, _)| node.index() < super::GENERATED)
            .collect();
        tracks.sort_by_key(|(node, _)| **node);
        format!(
            "{:?} {:?} {:?} {tracks:?}",
            page.viewport_scroll, page.container, page.background
        )
    };
    let mut pending = vec![(&kept.fragments[..], &fresh.fragments[..], Vec::new())];
    while let Some((a, b, path)) = pending.pop() {
        for (index, (a, b)) in a.iter().zip(b).enumerate() {
            let (left, right) = (describe(a), describe(b));
            if left != right || !same_pixels(a, b) {
                return Some(format!(
                    "at {path:?}[{index}]\n kept: {left}\nfresh: {right}"
                ));
            }
            let mut path = path.clone();
            path.push((index, a.node));
            pending.push((&a.children, &b.children, path));
        }
        if a.len() != b.len() {
            return Some(format!(
                "at {path:?}: {} and {} fragments",
                a.len(),
                b.len()
            ));
        }
    }
    let (left, right) = (page(kept), page(fresh));
    (left != right).then(|| format!("page\n kept: {left}\nfresh: {right}"))
}
