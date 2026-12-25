use crate::hash::HashSet;
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use url::Url;

use super::frame_sandbox::Restrictions;
use super::{
    Browse, FrameLoad, FrameNavigation, LoadError, Network, Page, document_base, resource_address,
};
use crate::{
    css::Viewport,
    html::{Document, NodeId, forms},
    js::PointerClick,
    layout::{BoxPaint, Fragment, FragmentKind, LayoutPage, Rect, TextMeasurer, edit_where},
};

pub(super) const MAX_INLINE_FRAMES: usize = 128;
const MAX_DEPTH: usize = 4;
const FRAME_NAVIGATION_TIMEOUT: Duration = Duration::from_secs(8);
const FRAME_DOCUMENT_TIMEOUT: Duration = Duration::from_secs(20);
const FRAME_LOAD_TIMEOUT: Duration = Duration::from_secs(2);

fn frame_load_timeout(source: &Source, inert: bool) -> Duration {
    // Script-created active documents can load a dependency graph.
    // Use the ordinary document deadline for that network work.
    // The caller's overall deadline and JS task budgets remain independent.
    if !inert
        && matches!(source, Source::Url(url)
        if matches!(url.scheme(), "http" | "https"))
    {
        FRAME_DOCUMENT_TIMEOUT
    } else {
        FRAME_LOAD_TIMEOUT
    }
}

#[derive(Default)]
pub(super) struct InlineFrames {
    focused: Option<NodeId>,
    slots: BTreeMap<NodeId, Slot>,
    revision: Option<u64>,
}

struct Slot {
    source: Source,
    network: Network,
    page: Option<Rc<RefCell<Page>>>,
    scroll: bool,
    pending: bool,
    restrictions: Restrictions,
    in_view: bool,
}

#[derive(Clone, PartialEq, Eq)]
enum Source {
    Url(Url),
    Markup(String),
    Blank,
}

pub(super) fn refresh(page: &mut Page, network: &Network) {
    let revision = page.document().revision;
    if page.inline_frames.revision == Some(revision) || page.frame_ancestors.len() >= MAX_DEPTH {
        return;
    }
    page.inline_frames.revision = Some(revision);
    if !page.document().may_have_iframes && page.inline_frames.slots.is_empty() {
        return;
    }
    page.document.prune_frame_windows();
    let base = document_base(page.document(), &page.url);
    let candidates = page
        .document()
        .walk(Document::ROOT)
        .filter_map(|(id, node)| {
            if !forms::is_html(node, "iframe") {
                return None;
            }
            let source = if let Some(markup) = node.attribute("srcdoc") {
                if markup.is_empty() && node.attribute("sandbox").is_none() {
                    Source::Blank
                } else {
                    Source::Markup(markup.to_owned())
                }
            } else {
                match node.attribute("src").map(str::trim) {
                    None | Some("" | "about:blank") => Source::Blank,
                    Some(src) => Source::Url(resource_address(&base, src)?),
                }
            };
            let scroll = !node
                .attribute("scrolling")
                .is_some_and(|value| value.eq_ignore_ascii_case("no"));
            let restrictions = if matches!(&source, Source::Markup(_)) {
                Restrictions::INERT
            } else {
                page.frame_restrictions.union(Restrictions::of(node))
            };
            Some((id, source, scroll, restrictions))
        })
        .take(MAX_INLINE_FRAMES)
        .collect::<Vec<_>>();
    page.document
        .sync_frame_names(candidates.iter().map(|(id, ..)| *id));
    let retained = candidates
        .iter()
        .map(|(id, ..)| *id)
        .collect::<HashSet<_>>();
    page.inline_frames
        .slots
        .retain(|id, _| retained.contains(id));
    let parent_layout = candidates
        .iter()
        .any(|(id, source, _, restrictions)| {
            page.inline_frames.slots.get(id).is_none_or(|slot| {
                slot.source != *source || slot.restrictions.inert != restrictions.inert
            })
        })
        .then(|| {
            let mut measure = crate::raster::RasterMeasurer::new().ok()?;
            Some(page.document.layout_for_paint(
                page.viewport,
                &page.resources,
                &mut measure,
                !page.frame_ancestors.is_empty(),
            ))
        })
        .flatten();
    for (id, source, scroll, restrictions) in candidates {
        if let Some(slot) = page.inline_frames.slots.get_mut(&id)
            && slot.source == source
            && slot.restrictions.inert == restrictions.inert
        {
            slot.scroll = scroll;
            slot.restrictions = restrictions;
            continue;
        }
        if page.inline_frames.focused == Some(id) {
            page.clear_frame_focus();
        }
        page.inline_frames.slots.remove(&id);
        if source == Source::Blank {
            page.document.reset_blank_frame(id);
            page.document.queue_frame_load(id);
        }
        let node = page.document().node(id);
        let dimensions = |attribute: &str, default: f64| {
            node.attribute(attribute)
                .and_then(|value| value.trim().parse::<u32>().ok())
                .map_or(default, |value| f64::from(value.min(8192)))
        };
        let fallback = Viewport {
            width: dimensions("width", 300.0),
            height: dimensions("height", 150.0),
        };
        let viewport = parent_layout
            .as_ref()
            .and_then(|layout| layout.box_data(id))
            .map_or(fallback, |(rect, paint)| {
                let area = content_box(rect, paint);
                Viewport {
                    width: area.width,
                    height: area.height,
                }
            });
        let target = match &source {
            Source::Url(url) => url,
            Source::Markup(_) | Source::Blank => &base,
        };
        let network = network.inline_frame_network(target, &page.url, viewport, restrictions.inert);
        let pending = source != Source::Blank;
        page.inline_frames.slots.insert(
            id,
            Slot {
                source,
                network,
                page: None,
                scroll,
                pending,
                restrictions,
                in_view: false,
            },
        );
    }
}

fn load(
    parent: &Page,
    network: &Network,
    url: Url,
    post: Option<super::submission::Post>,
    source: &Url,
    deadline: Instant,
    budget: &Cell<usize>,
    cancel: &AtomicBool,
    restrictions: Restrictions,
    window: crate::js::windows::FrameWindow,
) -> Result<Page, LoadError> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err(LoadError::BlockedFrame);
    }
    let Some(remaining) = budget.get().checked_sub(1) else {
        return Err(LoadError::Budget);
    };
    budget.set(remaining);
    let mut ancestors = parent.frame_ancestors.clone();
    ancestors.push(parent.url.clone());
    let secure = ancestors.iter().any(|url| url.scheme() == "https");
    network
        .load_document(
            Browse::Frame(
                url,
                FrameLoad {
                    post,
                    source,
                    ancestors,
                    policy: Some(&parent.frame_sources),
                    secure,
                    deadline,
                    budget: Some(budget),
                    restrictions,
                    window: Some(window),
                },
            ),
            false,
            None,
            cancel,
        )
        .map(super::BrowseResult::page)
}

fn content_box(border_box: Rect, paint: &BoxPaint) -> Rect {
    let [top, right, bottom, left] =
        [0, 1, 2, 3].map(|side| paint.border_width[side] + paint.padding[side]);
    Rect {
        x: left,
        y: top,
        width: (border_box.width - left - right).max(0.0),
        height: (border_box.height - top - bottom).max(0.0),
    }
}

fn clipped_scene(
    layout: &mut LayoutPage,
    hosts: &[NodeId],
    mut child: impl FnMut(NodeId, Viewport) -> Option<(LayoutPage, bool)>,
) {
    let hosts = |fragment: &Fragment| {
        fragment.node.is_some_and(|node| hosts.contains(&node))
            && matches!(fragment.kind, FragmentKind::Box(_))
    };
    edit_where(&mut layout.fragments, hosts, |fragment, _| {
        if let (Some(id), FragmentKind::Box(paint)) = (fragment.node, &mut fragment.kind) {
            let area = content_box(fragment.rect, paint);
            let viewport = Viewport {
                width: area.width,
                height: area.height,
            };
            if let Some((mut embedded, scroll)) = child(id, viewport)
                && area.width > 0.0
                && area.height > 0.0
            {
                if embedded.background.3 != 0 {
                    paint.background = embedded.background;
                }
                paint.scroll_max = if scroll {
                    [
                        (embedded.content_width() - area.width).max(0.),
                        (embedded.container.height - area.height).max(0.),
                    ]
                } else {
                    [0.; 2]
                };
                paint.scroll_hidden = embedded.viewport_scroll.user.map(|allowed| !allowed);
                // Node identifiers and hit testing are local to the child document.
                let mut descendants = embedded.fragments.iter_mut().collect::<Vec<_>>();
                while let Some(descendant) = descendants.pop() {
                    descendant.node = None;
                    if let FragmentKind::Box(paint) = &mut descendant.kind {
                        paint.embed_in_frame();
                    }
                    descendants.extend(descendant.children.iter_mut());
                }
                for root in &mut embedded.fragments {
                    root.rect = root.rect.offset(area.x, area.y);
                }
                fragment.children = embedded.fragments.into();
            }
        }
    });
}

impl InlineFrames {
    pub(super) fn apply_preferences(&mut self, settings: &std::sync::Arc<super::Settings>) -> bool {
        let mut redraw = false;
        for slot in self.slots.values_mut() {
            slot.network.preferences = Some(settings.clone());
            if let Some(page) = &slot.page {
                redraw |= page.borrow_mut().apply_preferences(&slot.network, settings);
            }
        }
        redraw
    }

    pub(super) fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    pub(super) fn paint(
        &self,
        layout: &mut LayoutPage,
        measure: &mut impl TextMeasurer,
        parent: &crate::js::ScriptPage,
    ) {
        if !self.slots.is_empty() {
            let hosts = self.slots.keys().copied().collect::<Vec<_>>();
            clipped_scene(layout, &hosts, |id, viewport| {
                if viewport.width <= 0.0 || viewport.height <= 0.0 {
                    return None;
                }
                let slot = self.slots.get(&id)?;
                if slot.source == Source::Blank {
                    return Some((
                        parent.blank_frame_layout(id, viewport, measure)?,
                        slot.scroll,
                    ));
                }
                Some((
                    slot.page.as_ref()?.borrow().layout(viewport, measure),
                    slot.scroll,
                ))
            });
        }
    }

    pub(super) fn paint_for_render(
        &mut self,
        layout: &mut LayoutPage,
        measure: &mut impl TextMeasurer,
        animate: bool,
        parent: &crate::js::ScriptPage,
    ) -> bool {
        let mut retry = false;
        if !self.slots.is_empty() {
            let hosts = self.slots.keys().copied().collect::<Vec<_>>();
            clipped_scene(layout, &hosts, |id, viewport| {
                let slot = self.slots.get_mut(&id)?;
                if slot.source == Source::Blank {
                    return Some((
                        parent.blank_frame_layout(id, viewport, measure)?,
                        slot.scroll,
                    ));
                }
                slot.network.viewport = viewport;
                let mut frame = slot.page.as_ref()?.borrow_mut();
                let page = &mut *frame;
                if page.viewport.width != viewport.width || page.viewport.height != viewport.height
                {
                    page.set_viewport(viewport);
                }
                if animate {
                    page.enable_css_animations();
                }
                let (layout, child_retry) = page.render_layout(viewport, measure, 1.0);
                retry |= child_retry;
                Some((layout, slot.scroll))
            });
        }
        retry
    }
    pub(super) fn animation_frame_delay(&self) -> Option<Duration> {
        self.slots
            .values()
            .filter_map(|slot| slot.page.as_ref())
            .filter_map(|page| page.borrow().animation_frame_delay())
            .min()
    }
}

impl Page {
    pub(crate) fn prioritize_visible_frames(
        &mut self,
        layout: &LayoutPage,
        size: Viewport,
        scroll: f64,
    ) {
        if !self.inline_frames.slots.values().any(|slot| slot.pending) {
            return;
        }
        let viewport = Rect {
            x: self.viewport_left(),
            y: scroll,
            width: size.width,
            height: size.height,
        };
        for slot in self.inline_frames.slots.values_mut() {
            slot.in_view = false;
        }
        for (rect, fragment) in layout.fragments() {
            if let Some(id) = fragment.node
                && let Some(slot) = self.inline_frames.slots.get_mut(&id)
                && slot.pending
                && let Some(visible) = rect.intersection(viewport)
            {
                let x = visible.x + visible.width / 2.0;
                let y = visible.y + visible.height / 2.0;
                slot.in_view = layout.node_at(x, y) == Some(id);
            }
        }
    }

    fn install_frame_page(&mut self, node: NodeId, page: Option<Page>) {
        let slot = self.inline_frames.slots.get_mut(&node).unwrap();
        slot.page = page.map(|page| Rc::new(RefCell::new(page)));
        slot.pending = false;
        self.document.set_frame_page(
            node,
            slot.page.as_ref().filter(|_| !slot.restrictions.inert),
        );
        self.document.queue_frame_load(node);
    }

    /// Pending work stays in the existing frame queue. A failed, removed
    /// or budget-limited frame must never keep the parent interactive forever.
    pub(super) fn update_frame_load_state(&mut self) {
        if !self.document.waiting_for_frames() {
            return;
        }
        let waiting = self.inline_frames.slots.iter().any(|(&node, slot)| {
            slot.pending
                && !self
                    .document()
                    .node(node)
                    .attribute("loading")
                    .is_some_and(|s| s.eq_ignore_ascii_case("lazy"))
        });
        if !waiting || self.frame_count() >= MAX_INLINE_FRAMES {
            self.document.frames_ready();
        }
    }

    pub(super) fn load_pending_frames(
        &mut self,
        limit: usize,
        deadline: Instant,
        budget: &Cell<usize>,
        cancel: &AtomicBool,
    ) -> bool {
        self.load_pending_frames_inner(limit, deadline, budget, cancel, false)
    }

    fn load_pending_frames_inner(
        &mut self,
        limit: usize,
        deadline: Instant,
        budget: &Cell<usize>,
        cancel: &AtomicBool,
        dynamic: bool,
    ) -> bool {
        let mut changed = false;
        for _ in 0..limit {
            if cancel.load(Ordering::Relaxed) || Instant::now() >= deadline || budget.get() == 0 {
                break;
            }
            let Some((&node, slot)) = self
                .inline_frames
                .slots
                .iter()
                .filter(|(_, slot)| slot.pending)
                .min_by_key(|(_, slot)| !slot.in_view)
            else {
                break;
            };
            let (source, network, restrictions) =
                (slot.source.clone(), slot.network.clone(), slot.restrictions);
            let timeout = if dynamic {
                frame_load_timeout(&source, restrictions.inert)
            } else {
                FRAME_LOAD_TIMEOUT
            };
            let deadline = deadline.min(Instant::now() + timeout);
            let window = self.document.frame_window(node);
            let child = match source {
                Source::Url(url) => load(
                    self,
                    &network,
                    url,
                    None,
                    &self.url,
                    deadline,
                    budget,
                    cancel,
                    restrictions,
                    window,
                )
                .ok(),
                Source::Markup(markup) => {
                    budget.set(budget.get() - 1);
                    let mut child = network.inline_markup(self, &markup, cancel);
                    child.document.attach_frame_window(window, &child.url, true);
                    Some(child)
                }
                Source::Blank => unreachable!("blank frames have no pending load"),
            };
            changed |= child.is_some();
            self.install_frame_page(node, child);
        }
        self.update_frame_load_state();
        changed
    }

    /// Collect child console output for developer tools.
    pub fn take_embedded_output(&mut self) -> Vec<String> {
        let mut output = Vec::new();
        for page in self
            .inline_frames
            .slots
            .values()
            .filter_map(|slot| slot.page.as_ref())
        {
            let mut page = page.borrow_mut();
            output.extend(page.document.take_output());
            output.extend(page.take_embedded_output());
        }
        output
    }

    /// Script errors from direct child frames for headless diagnostics.
    #[doc(hidden)]
    pub fn embedded_script_errors(&self) -> impl Iterator<Item = crate::js::Error> + '_ {
        self.inline_frames
            .slots
            .values()
            .filter_map(|slot| slot.page.as_ref())
            .flat_map(|page| page.borrow().document.errors().to_owned())
    }

    pub fn next_embedded_task_delay(&self) -> Option<Duration> {
        self.next_frame_delay(self.frame_count() < MAX_INLINE_FRAMES)
    }

    pub fn has_pending_embedded_loads(&self) -> bool {
        self.frame_count() < MAX_INLINE_FRAMES && self.pending_in_frame_tree()
    }

    pub fn has_pending_embedded_work(&self) -> bool {
        self.document.has_pending_window_tasks()
            || self.document.has_frame_submissions()
            || self
                .inline_frames
                .slots
                .values()
                .filter_map(|slot| slot.page.as_ref())
                .any(|page| {
                    let page = page.borrow();
                    page.document.has_parent_activity()
                        || page.has_pending_fetch()
                        || page.scripts_have_navigation()
                        || page.has_pending_images()
                        || page.intersection_sample_delay().is_some()
                        || page.next_timer_delay() == Some(Duration::ZERO)
                        || page.has_pending_embedded_work()
                })
    }

    fn pending_in_frame_tree(&self) -> bool {
        self.inline_frames.slots.values().any(|slot| {
            slot.pending
                || slot
                    .page
                    .as_ref()
                    .is_some_and(|page| page.borrow().pending_in_frame_tree())
        })
    }

    fn frame_count(&self) -> usize {
        self.inline_frames
            .slots
            .values()
            .filter_map(|slot| slot.page.as_ref())
            .map(|page| 1 + page.borrow().frame_count())
            .sum()
    }

    fn next_frame_delay(&self, can_load: bool) -> Option<Duration> {
        if self.document.has_frame_submissions() {
            return Some(Duration::ZERO);
        }
        self.inline_frames
            .slots
            .values()
            .filter_map(|slot| slot.page.as_ref())
            .flat_map(|page| {
                let page = page.borrow();
                [
                    // A parent can enqueue child reactions after the host
                    // already polled frames, with no timer left to wake it.
                    page.document
                        .has_parent_activity()
                        .then_some(Duration::ZERO),
                    page.has_pending_fetch()
                        .then_some(Duration::from_millis(20)),
                    page.next_timer_delay(),
                    page.intersection_sample_delay(),
                    page.has_pending_images()
                        .then_some(Duration::from_millis(20)),
                    page.scripts_have_navigation().then_some(Duration::ZERO),
                    page.next_frame_delay(can_load),
                ]
            })
            .flatten()
            .chain(
                (can_load && self.inline_frames.slots.values().any(|slot| slot.pending))
                    .then_some(Duration::from_millis(20)),
            )
            .min()
    }

    pub fn poll_embedded_tasks(&mut self, cancel: &AtomicBool) -> bool {
        let remaining = Cell::new(MAX_INLINE_FRAMES.saturating_sub(self.frame_count()).min(3));
        self.poll_frame_tasks(cancel, &remaining)
    }

    fn poll_frame_tasks(&mut self, cancel: &AtomicBool, remaining: &Cell<usize>) -> bool {
        if cancel.load(Ordering::Relaxed) || crate::js::input::pending() {
            return false;
        }
        // Named form submissions navigate the selected browsing context.
        // They leave the src attribute untouched and use the same frame
        // restrictions, budgets and origin checks as ordinary iframe loads.
        let mut changed = false;
        let deadline = Instant::now() + FRAME_NAVIGATION_TIMEOUT;
        for _ in 0..3 {
            if Instant::now() >= deadline || cancel.load(Ordering::Relaxed) {
                break;
            }
            let Some((node, submission)) = self.document.take_frame_submission() else {
                break;
            };
            let Some(slot) = self.inline_frames.slots.get(&node) else {
                continue;
            };
            let entry = self.document().node(node);
            if slot.restrictions.inert
                || entry.attribute("srcdoc").is_some()
                || !forms::ancestors(self.document(), node).any(|id| id == Document::ROOT)
            {
                continue;
            }
            let restrictions = slot.restrictions;
            let network = slot.network.inline_frame_network(
                &submission.url,
                &self.url,
                slot.network.viewport,
                false,
            );
            let window = self.document.frame_window(node);
            let budget = Cell::new(
                MAX_INLINE_FRAMES.saturating_sub(self.frame_count())
                    + usize::from(slot.page.is_some()),
            );
            let page = load(
                self,
                &network,
                submission.url,
                submission.post,
                &submission.source,
                deadline,
                &budget,
                cancel,
                restrictions,
                window,
            )
            .ok();
            self.install_frame_page(node, page);
            changed = true;
        }
        changed |= self.load_pending_frames_inner(
            1,
            Instant::now() + FRAME_DOCUMENT_TIMEOUT,
            remaining,
            cancel,
            true,
        );
        let mut navigations = Vec::new();
        for (&id, slot) in &mut self.inline_frames.slots {
            if crate::js::input::pending() {
                break;
            }
            let Some(shared) = &slot.page else { continue };
            let mut frame = shared.borrow_mut();
            let page = &mut *frame;
            // A frame receiving direct input may need a full script turn
            // to process the follow-up message. Keep the document watchdog
            // and return to the shorter callback cap when focus moves.
            page.scripts()
                .set_callback_budget(if self.inline_frames.focused == Some(id) {
                    Duration::from_secs(10)
                } else {
                    Duration::from_secs(6)
                });
            let (images_changed, images_finished, painted) = page.poll_images();
            let mut child_changed =
                page.scripts().take_parent_activity() | page.scripts().poll_fetch();
            let revision = page.scripts().visual_revision();
            let batch_start = Instant::now();
            for _ in 0..8 {
                if crate::js::input::pending() || !page.scripts().poll_timer() {
                    break;
                }
                if batch_start.elapsed() >= Duration::from_millis(16) {
                    break;
                }
            }
            // A timer can run without invalidating layout or resources.
            // Keep navigation and frame messages independently scheduled.
            child_changed |= page.scripts().visual_revision() != revision
                || page.scripts().needs_script_resources()
                || page.has_history_changes();
            if child_changed {
                page.sync_script_url();
                slot.network.refresh_assets(page, cancel);
            }
            let sample_due = page.intersection_sample_delay() == Some(Duration::ZERO);
            changed |= child_changed
                | images_changed
                | images_finished
                | painted
                | sample_due
                | page.poll_frame_tasks(cancel, remaining);
            let target = page.scripts().take_navigation();
            let submission = if slot.restrictions.forms {
                page.scripts().take_form_submission();
                None
            } else {
                page.take_scripted_form_submission(&slot.network.preferences())
                    .ok()
                    .flatten()
            };
            let navigation = submission
                .map(|form| (form.url, form.post, form.source))
                .or_else(|| {
                    let url = resource_address(&page.url, &target?)?;
                    (url != page.url).then(|| (url, None, page.url.clone()))
                });
            if let Some((url, post, source)) = navigation {
                navigations.push((
                    id,
                    url,
                    post,
                    source,
                    slot.network.with_viewport(page.viewport),
                    slot.restrictions,
                ));
            }
        }
        let budget = Cell::new(MAX_INLINE_FRAMES);
        let deadline = Instant::now() + FRAME_NAVIGATION_TIMEOUT;
        for (id, url, post, source, network, restrictions) in navigations {
            let window = self.document.frame_window(id);
            if let Ok(page) = load(
                self,
                &network,
                url,
                post,
                &source,
                deadline,
                &budget,
                cancel,
                restrictions,
                window,
            ) {
                self.install_frame_page(id, Some(page));
                changed = true;
            }
        }
        changed
    }

    pub(super) fn inline_link_at(
        &self,
        layout: &LayoutPage,
        id: NodeId,
        point: (f64, f64),
        measure: &mut impl TextMeasurer,
    ) -> Option<(Url, Url)> {
        let slot = self.inline_frames.slots.get(&id)?;
        if slot.restrictions.inert {
            return None;
        }
        let child = slot.page.as_ref()?.borrow();
        let (rect, paint) = layout.box_data(id)?;
        let area = content_box(rect, paint);
        let (x, y) = point;
        if !area.contains(x, y) {
            return None;
        }
        let viewport = Viewport {
            width: area.width,
            height: area.height,
        };
        let child_layout = child.layout(viewport, measure);
        child.link_at(
            &child_layout,
            viewport,
            (
                x - area.x + paint.scroll_offset[0],
                y - area.y + paint.scroll_offset[1],
            ),
            measure,
        )
    }

    pub(crate) fn clear_frame_focus(&mut self) {
        self.inline_frames.focused = None;
    }

    pub(crate) fn frame_key(&mut self, event: &crate::js::KeyboardInput) -> bool {
        let Some(id) = self.inline_frames.focused else {
            return false;
        };
        let Some(slot) = self.inline_frames.slots.get_mut(&id) else {
            return false;
        };
        if slot.restrictions.inert {
            return false;
        }
        let Some(child) = slot.page.as_mut() else {
            return false;
        };
        let mut frame = child.borrow_mut();
        let child = &mut *frame;
        if child.frame_key(event) {
            return true;
        }
        let doc = child.document();
        let focused = child.forms().focused(doc);
        let target = focused
            .or_else(|| {
                doc.walk(Document::ROOT)
                    .find_map(|(i, n)| (n.name() == Some("body")).then_some(i))
            })
            .unwrap_or(Document::ROOT);
        let allowed = child.scripts().keyboard(target, event);
        if allowed
            && event.key == " "
            && focused.is_some()
            && matches!(
                forms::input(child.document().node(target)),
                Some(forms::Input::Checkbox | forms::Input::Radio)
            )
        {
            let _ = child.scripts().click(target);
        }
        true
    }

    pub(super) fn activate_inline(
        &mut self,
        layout: &LayoutPage,
        point: (f64, f64),
        input: PointerClick,
        cancel: &AtomicBool,
        measure: &mut impl TextMeasurer,
    ) -> Result<Option<FrameNavigation>, LoadError> {
        if !input.middle {
            self.clear_frame_focus();
        }
        let Some((id, [x, y])) = layout.node_hit_at(point.0, point.1) else {
            return Ok(None);
        };
        let Some(slot) = self.inline_frames.slots.get_mut(&id) else {
            return Ok(None);
        };
        let Some(child) = &mut slot.page else {
            return Ok(Some(FrameNavigation::Stay));
        };
        let mut frame = child.borrow_mut();
        let child = &mut *frame;
        let Some((rect, paint)) = layout.box_data(id) else {
            return Ok(Some(FrameNavigation::Stay));
        };
        let area = content_box(rect, paint);
        if !area.contains(x, y) {
            return Ok(Some(FrameNavigation::Stay));
        }
        let viewport = Viewport {
            width: area.width,
            height: area.height,
        };
        let child_layout = child.layout(viewport, measure);
        if !input.middle && !slot.restrictions.inert {
            self.inline_frames.focused = Some(id);
            child.scripts().set_callback_budget(Duration::from_secs(10));
        }
        let point = (
            x - area.x + paint.scroll_offset[0],
            y - area.y + paint.scroll_offset[1],
        );
        // Pointer coordinates belong to the child viewport, even in nested or scrolled frames.
        let input = PointerClick {
            viewport_point: input.viewport_point.map(|_| [x - area.x, y - area.y]),
            ..input
        };
        if let Some(action) = child.activate_inline(&child_layout, point, input, cancel, measure)? {
            return Ok(Some(action));
        }
        let Some(node) = child_layout.node_at(point.0, point.1) else {
            return Ok(Some(FrameNavigation::Stay));
        };
        let target = std::iter::successors(Some(node), |&id| child.document().node(id).parent)
            .find(|&id| child.document().node(id).name().is_some())
            .unwrap_or(node);
        if !child
            .scripts()
            .pointer_click(target, input)
            .unwrap_or(false)
        {
            // preventDefault cancels navigation, not changes made by the handler.
            slot.network.refresh_assets(child, cancel);
            return Ok(Some(FrameNavigation::Stay));
        }
        let scripted = child
            .scripts()
            .take_navigation()
            .and_then(|target| child.url.join(&target).ok());
        let source = child.url.clone();
        let url = if let Some(url) = scripted {
            url
        } else {
            let Some(link) = child.link_target(target) else {
                if !input.middle {
                    let doc = child.document();
                    let elements = std::iter::successors(Some(target), |&id| doc.node(id).parent);
                    if let Some(details) = elements
                        .clone()
                        .find_map(|id| forms::details_for_summary(doc, id))
                    {
                        child.scripts().toggle_details(details);
                    }
                }
                slot.network.refresh_assets(child, cancel);
                return Ok(Some(FrameNavigation::Stay));
            };
            if !matches!(link.url.scheme(), "http" | "https") {
                return Ok(Some(FrameNavigation::Stay));
            }
            let modified = input.middle || input.control || input.meta;
            if link.new_context || modified {
                if slot.restrictions.popups {
                    return Ok(Some(FrameNavigation::Stay));
                }
                return Ok(Some(FrameNavigation::NewTab {
                    url: link.url,
                    source,
                    foreground: !modified || input.shift,
                }));
            }
            let top = link.target.is_some_and(|target| {
                target.eq_ignore_ascii_case("_top")
                    || target.eq_ignore_ascii_case("_parent") && self.frame_ancestors.is_empty()
            });
            if top && slot.restrictions.top_navigation && !slot.restrictions.inert {
                return Ok(Some(FrameNavigation::Stay));
            }
            if top && !slot.restrictions.top_navigation && source.origin() == self.url.origin() {
                return Ok(Some(FrameNavigation::Top {
                    url: link.url,
                    source,
                }));
            }
            link.url
        };
        drop(frame);
        let network = slot.network.with_viewport(viewport);
        let restrictions = slot.restrictions;
        let budget = Cell::new(MAX_INLINE_FRAMES);
        let window = self.document.frame_window(id);
        let child = load(
            self,
            &network,
            url,
            None,
            &source,
            Instant::now() + Duration::from_secs(12),
            &budget,
            cancel,
            restrictions,
            window,
        )?;
        self.install_frame_page(id, Some(child));
        Ok(Some(FrameNavigation::Stay))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn install_child(parent: &mut Page, url: &str, html: &str) {
        let id = parent.document().element_by_id("frame").unwrap();
        let frame = parent.document.frame_window(id);
        let url = Url::parse(url).unwrap();
        let mut child = Page::internal(url.clone(), html.into());
        child.scripts().attach_frame_window(frame, &url, false);
        parent.install_frame_page(id, Some(child));
    }

    #[test]
    fn frame_timer_only_repaints_after_a_visible_change() {
        let mut parent = Page::internal(
            Url::parse("https://example.org/host").unwrap(),
            "<iframe id=frame src='/child'></iframe>".into(),
        );
        refresh(&mut parent, &Network::default());
        install_child(&mut parent, "https://example.org/child", "<p>start</p>");
        let id = parent.document().element_by_id("frame").unwrap();
        let child = parent.inline_frames.slots[&id].page.clone().unwrap();
        let cancel = AtomicBool::new(false);
        parent.poll_embedded_tasks(&cancel);
        child
            .borrow_mut()
            .scripts()
            .evaluate("var ticks=0; setTimeout(()=>ticks++,0)")
            .unwrap();
        assert!(!parent.poll_embedded_tasks(&cancel));
        assert_eq!(
            child.borrow_mut().scripts().evaluate("ticks").unwrap(),
            crate::js::Value::Number(1.0)
        );
        child
            .borrow_mut()
            .scripts()
            .evaluate("setTimeout(()=>document.querySelector('p').textContent='done',0)")
            .unwrap();
        assert!(parent.poll_embedded_tasks(&cancel));
    }

    #[test]
    fn parent_access_wakes_an_idle_frame_for_its_checkpoint() {
        let mut parent = Page::internal(
            Url::parse("https://example.org/host").unwrap(),
            "<iframe id=frame src='/child'></iframe>".into(),
        );
        refresh(&mut parent, &Network::default());
        install_child(
            &mut parent,
            "https://example.org/child",
            "<p>start</p><script>function update(){Promise.resolve().then(()=>document.title='done')}</script>",
        );
        let cancel = AtomicBool::new(false);
        parent.poll_embedded_tasks(&cancel);
        assert_eq!(parent.next_embedded_task_delay(), None);
        parent
            .scripts()
            .evaluate("frame.contentWindow.update()")
            .unwrap();
        assert_eq!(parent.next_embedded_task_delay(), Some(Duration::ZERO));
        assert!(parent.has_pending_embedded_work());
        assert!(parent.poll_embedded_tasks(&cancel));
        assert_eq!(parent.next_embedded_task_delay(), None);
        assert_eq!(
            parent
                .scripts()
                .evaluate("frame.contentDocument.title==='done'")
                .unwrap(),
            crate::js::Value::Boolean(true)
        );
    }

    #[test]
    fn adjacent_parent_jobs_do_not_share_an_expired_frame_deadline() {
        use crate::js::{Limits, ScriptPage, Value};
        let url = Url::parse("https://example.org/host").unwrap();
        let mut parent = Page::internal(url.clone(), String::new());
        parent.document = Box::new(ScriptPage::parse(
            "<iframe id=frame src='/child'></iframe>",
            Limits::for_browsing(),
        ));
        parent.document.set_location(&url);
        refresh(&mut parent, &Network::default());
        install_child(
            &mut parent,
            "https://example.org/child",
            "<script>function work(){let n=0;for(let i=0;i<5000;i++)n+=i%3;return n}</script>",
        );
        // A short task finishes before its first periodic time check.
        // The following job crosses the check before the host polls frames.
        parent.scripts().set_callback_budget(Duration::ZERO);
        parent
            .scripts()
            .evaluate("var child; setTimeout(()=>{child=frame.contentWindow;child.document},0)")
            .unwrap();
        assert!(parent.scripts().poll_timer());
        assert!(parent.scripts().errors().is_empty());
        parent.scripts().set_callback_budget(Duration::from_secs(6));
        assert_eq!(
            parent.scripts().evaluate("child.work()").unwrap(),
            Value::Number(4999.0)
        );
    }

    #[test]
    fn active_frame_loads_share_the_document_deadline() {
        let parent = Url::parse("https://example.org/page").unwrap();
        let local = Source::Url(parent.join("frame").unwrap());
        let remote = Source::Url(Url::parse("https://example.org:8443/frame").unwrap());
        assert_eq!(frame_load_timeout(&local, false), FRAME_DOCUMENT_TIMEOUT);
        assert_eq!(frame_load_timeout(&local, true), FRAME_LOAD_TIMEOUT);
        assert_eq!(frame_load_timeout(&remote, false), FRAME_DOCUMENT_TIMEOUT);
    }

    #[test]
    fn same_origin_frames_forward_dom_events_and_invalidate_old_handles() {
        use crate::js::Value;
        let mut parent = Page::internal(
            Url::parse("https://example.org/host").unwrap(),
            "<iframe id=frame src='/todo'></iframe>".into(),
        );
        refresh(&mut parent, &Network::default());
        install_child(
            &mut parent,
            "https://example.org/todo",
            r#"
            <input class="todo"><button>test</button>
            <script>
            var calls=0;
            const input=document.querySelector("input");
            input.addEventListener("keydown",e=>{
                if(e.key==="Enter"&&e.keyCode===13){
                    e.preventDefault();document.title=input.value;calls++;
                }
            });
            document.querySelector("button").onclick=()=>{calls++};
            function active(){return input}
            </script>"#,
        );
        assert_eq!(parent.scripts().evaluate(r#"
            const view=frame.contentWindow, doc=frame.contentDocument, item=doc.querySelector(".todo");
            item.focus();
            item.value="alive";
            let event=new KeyboardEvent("keydown",{key:"Enter",keyCode:13,bubbles:true,cancelable:true});
            const dispatched=item.dispatchEvent(event);
            Array.from(doc.querySelectorAll("button"))[0].click();
            doc===view.document && item.ownerDocument===doc && doc.defaultView===view &&
              view.active()===item && !dispatched && event.defaultPrevented && doc.title==="alive" &&
              view.calls===2 && item.getBoundingClientRect().width>0
        "#).unwrap(),Value::Boolean(true));
        assert_eq!(
            parent
                .scripts()
                .evaluate(
                    r#"
            const list = doc.querySelectorAll("input");
            let syntax = false, missing = false;
            try { doc.querySelector("") } catch (e) {
                syntax = "code" in e && e.code === 12 && e.constructor === view.DOMException;
            }
            try { doc.querySelector() } catch (e) { missing = e.constructor === view.TypeError }
            syntax && missing && list instanceof view.NodeList && !(list instanceof NodeList) &&
                Object.getPrototypeOf(list) === view.NodeList.prototype &&
                "item" in list && !("missing" in list)
        "#
                )
                .unwrap(),
            Value::Boolean(true)
        );
        parent.scripts().collect_garbage();
        parent.poll_embedded_tasks(&AtomicBool::new(false));
        assert_eq!(
            parent
                .scripts()
                .evaluate("item===view.active() && view.calls===2")
                .unwrap(),
            Value::Boolean(true)
        );
        install_child(&mut parent, "https://example.org/new", "<input class=todo>");
        assert_eq!(
            parent
                .scripts()
                .evaluate(
                    r#"
            let revoked=false;
            try {item.value="stale"}catch(error){revoked=error.name==="SecurityError"}
            revoked && frame.contentWindow===view && view.document!==doc &&
                view.document.querySelector("input").value===""
        "#
                )
                .unwrap(),
            Value::Boolean(true)
        );
        install_child(
            &mut parent,
            "https://different.example.org/",
            "<p>cross origin</p>",
        );
        assert_eq!(
            parent
                .scripts()
                .evaluate(
                    r#"
            let blocked=false;
            try { view.document } catch(error){blocked=error.name==="SecurityError"}
            blocked && frame.contentDocument===null
        "#
                )
                .unwrap(),
            Value::Boolean(true)
        );
    }

    #[test]
    fn frame_handles_do_not_survive_sandboxing_or_detachment() {
        use crate::js::Value;
        for change in ["frame.setAttribute('sandbox','')", "frame.remove()"] {
            let mut parent = Page::internal(
                Url::parse("https://example.org/").unwrap(),
                "<iframe id=frame src='/todo'></iframe>".into(),
            );
            refresh(&mut parent, &Network::default());
            install_child(&mut parent, "https://example.org/todo", "<input>");
            parent
                .scripts()
                .evaluate("let doc=frame.contentDocument, node=doc.querySelector('input')")
                .unwrap();
            parent.scripts().evaluate(change).unwrap();
            assert_eq!(parent.scripts().evaluate("let n=0;try{node.value}catch(e){if(e.name==='SecurityError')n++}try{doc.title}catch(e){if(e.name==='SecurityError')n++}n").unwrap(),Value::Number(2.0));
        }
    }

    #[test]
    fn frames_in_the_viewport_load_before_offscreen_frames() {
        let host = Url::parse("https://example.org/").unwrap();
        let mut parent = Page::internal(
            host,
            concat!(
                "<iframe id=first srcdoc='<p>First</p>'></iframe>",
                "<div style='height:600px'></div>",
                "<iframe id=second srcdoc='<p>Second</p>'></iframe>"
            )
            .into(),
        );
        let network = Network::default();
        refresh(&mut parent, &network);
        let viewport = Viewport {
            width: 500.0,
            height: 400.0,
        };
        let layout = parent.layout(viewport, &mut crate::raster::RasterMeasurer::new().unwrap());
        parent.prioritize_visible_frames(&layout, viewport, 700.0);
        assert!(parent.load_pending_frames(
            1,
            Instant::now() + Duration::from_secs(1),
            &Cell::new(1),
            &AtomicBool::new(false)
        ));
        let first = parent.document().element_by_id("first").unwrap();
        let second = parent.document().element_by_id("second").unwrap();
        assert!(parent.inline_frames.slots[&first].pending);
        assert!(parent.inline_frames.slots[&second].page.is_some());
    }

    #[test]
    fn cancelled_frame_click_still_loads_the_inserted_document() {
        let mut parent = Page::internal(
            Url::parse("https://example.org/host").unwrap(),
            "<iframe id=frame src='https://example.net/widget'></iframe>".into(),
        );
        let network = Network::default();
        refresh(&mut parent, &network);
        install_child(
            &mut parent,
            "https://example.net/widget",
            r#"
            <button>Open</button><script>
            document.querySelector("button").addEventListener("click", event => {
                event.preventDefault();
                let item = document.createElement("iframe");
                item.srcdoc = "<p>Details</p>";
                document.body.appendChild(item);
            });
            </script>"#,
        );
        let viewport = Viewport {
            width: 400.0,
            height: 300.0,
        };
        let mut measure = crate::raster::RasterMeasurer::new().unwrap();
        let layout = parent.layout(viewport, &mut measure);
        let (text, _) = layout
            .fragments()
            .find(|(_, f)| matches!(&f.kind, FragmentKind::Text(t) if t.text == "Open"))
            .unwrap();
        let cancel = AtomicBool::new(false);
        parent
            .activate_inline(
                &layout,
                (text.x + 2.0, text.y + 2.0),
                PointerClick::default(),
                &cancel,
                &mut measure,
            )
            .unwrap();
        assert!(parent.has_pending_embedded_loads());
        parent.poll_embedded_tasks(&cancel);
        assert_eq!(parent.frame_count(), 2);
    }

    #[test]
    fn checkbox_click_dispatches_events_in_a_cross_origin_frame() {
        let mut parent = Page::internal(
            Url::parse("https://example.org/").unwrap(),
            "<iframe id=frame width=160 height=60 frameborder=0></iframe>".into(),
        );
        let node = parent.document().element_by_id("frame").unwrap();
        let url = Url::parse("https://example.net/widget").unwrap();
        let child = Page::internal(
            url.clone(),
            r#"<input id=check type=checkbox><script>
                const box = document.getElementById("check");
                const events = [];
                let position;
                box.addEventListener('click', e => position = [e.clientX, e.clientY]);
                box.addEventListener('keydown', e => document.title=e.code);
                for (const type of ["click", "input", "change"]) {
                    box.addEventListener(type, event => events.push(event.type + ":" + event.isTrusted));
                }
            </script>"#.into(),
        );
        let mut measure = crate::raster::RasterMeasurer::new().unwrap();
        let check = child.document().element_by_id("check").unwrap();
        let slot = Slot {
            source: Source::Url(url),
            page: Some(Rc::new(RefCell::new(child))),
            network: Network::default(),
            restrictions: Restrictions::default(),
            pending: false,
            scroll: false,
            in_view: true,
        };
        parent.inline_frames.slots.insert(node, slot);
        let layout = parent.layout(
            Viewport {
                width: 400.0,
                height: 300.0,
            },
            &mut measure,
        );
        let (rect, paint) = layout.box_data(node).unwrap();
        let area = content_box(rect, paint);
        let child_viewport = Viewport {
            width: area.width,
            height: area.height,
        };
        let child = parent.inline_frames.slots[&node]
            .page
            .as_ref()
            .unwrap()
            .borrow();
        let child_layout = child.layout(child_viewport, &mut measure);
        drop(child);
        let (check_rect, _) = child_layout.box_data(check).unwrap();
        let point = (
            check_rect.x + check_rect.width / 2.0,
            check_rect.y + check_rect.height / 2.0,
        );
        assert_eq!(child_layout.node_at(point.0, point.1), Some(check));
        let action = parent
            .activate_inline(
                &layout,
                (rect.x + area.x + point.0, rect.y + area.y + point.1),
                PointerClick {
                    viewport_point: Some([rect.x + area.x + point.0, rect.y + area.y + point.1]),
                    ..Default::default()
                },
                &AtomicBool::new(false),
                &mut measure,
            )
            .unwrap();
        assert!(matches!(action, Some(FrameNavigation::Stay)));
        assert!(parent.frame_key(&crate::js::KeyboardInput {
            key: "w".into(),
            code: "KeyW".into(),
            ..Default::default()
        }));
        let mut child = parent
            .inline_frames
            .slots
            .get_mut(&node)
            .unwrap()
            .page
            .as_mut()
            .unwrap()
            .borrow_mut();
        assert_eq!(child.title(), "KeyW");
        assert_eq!(
            child.scripts().evaluate("position[0]").unwrap(),
            crate::js::Value::Number(point.0)
        );
        assert_eq!(
            child.scripts().evaluate("position[1]").unwrap(),
            crate::js::Value::Number(point.1)
        );
        assert_eq!(
            child
                .scripts()
                .evaluate("box.checked + '/' + events.join(',')")
                .unwrap(),
            crate::js::Value::String("true/click:true,input:true,change:true".into())
        );
    }

    #[test]
    fn clicks_inside_a_scrolled_frame_use_the_child_document_coordinates() {
        let host = Url::parse("https://example.org/").unwrap();
        let mut parent = Page::internal(
            host.clone(),
            "<iframe id=frame width=160 height=60 frameborder=0></iframe>".into(),
        );
        let node = parent.document().element_by_id("frame").unwrap();
        let url = host.join("embedded").unwrap();
        parent.inline_frames.slots.insert(
            node,
            Slot {
                source: Source::Url(url.clone()),
                page: Some(Rc::new(RefCell::new(Page::internal(
                    url,
                    r#"<div style="height:100px"></div><a href="/next" target="_blank">Next</a>"#
                        .into(),
                )))),
                network: Network::default(),
                restrictions: Restrictions::default(),
                pending: false,
                scroll: true,
                in_view: false,
            },
        );
        let viewport = Viewport {
            width: 400.0,
            height: 300.0,
        };
        let mut measure = crate::raster::RasterMeasurer::new().unwrap();
        let mut layout = parent.layout(viewport, &mut measure);
        assert!(
            layout
                .scroll_regions()
                .any(|(id, [_, y])| id == node && y > 60.0)
        );
        layout.offset_scroll_contents(|id| (id == node).then_some([0.0, 60.0]));
        let (text, _) = layout.fragments().find(|(_, fragment)| {
            matches!(&fragment.kind, FragmentKind::Text(text) if text.text == "Next")
        }).unwrap();
        let point = (text.x + 2.0, text.y + 2.0);
        let mut click = |parent: &mut Page| {
            parent
                .activate_inline(
                    &layout,
                    point,
                    PointerClick::default(),
                    &AtomicBool::new(false),
                    &mut measure,
                )
                .unwrap()
        };
        assert!(
            matches!(click(&mut parent), Some(FrameNavigation::NewTab { url, source, .. })
            if url.path() == "/next" && source.path() == "/embedded")
        );
        let slot = parent.inline_frames.slots.get_mut(&node).unwrap();
        slot.restrictions.popups = true;
        assert!(matches!(click(&mut parent), Some(FrameNavigation::Stay)));
        let slot = parent.inline_frames.slots.get_mut(&node).unwrap();
        slot.page
            .as_ref()
            .unwrap()
            .borrow_mut()
            .scripts()
            .evaluate("document.querySelector('a').target = '_top'")
            .unwrap();
        assert!(
            matches!(click(&mut parent), Some(FrameNavigation::Top { url, .. })
            if url.path() == "/next")
        );
        let slot = parent.inline_frames.slots.get_mut(&node).unwrap();
        slot.restrictions.top_navigation = true;
        assert!(matches!(click(&mut parent), Some(FrameNavigation::Stay)));
    }
}
