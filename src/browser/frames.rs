use std::{
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

use url::Url;

use super::{LoadError, Network, Page, document_base, resource_address};
use crate::{
    css::{Color, Viewport},
    html::{Document, Namespace, NodeId},
    js::PointerClick,
    layout::{BoxPaint, Fragment, FragmentKind, LayoutPage, Rect, TextMeasurer},
};

const MAX_FRAMES: usize = 12;

pub(super) struct Frames {
    columns: Vec<Track>,
    rows: Vec<Track>,
    slots: Vec<Slot>,
}

struct Slot {
    node: NodeId,
    name: Option<String>,
    scroll: bool,
    page: Option<Page>,
}

pub(crate) enum FrameNavigation {
    Stay,
    Top {
        url: Url,
        source: Url,
    },
    NewTab {
        url: Url,
        source: Url,
        foreground: bool,
    },
}

impl Frames {
    pub(super) fn apply_preferences(
        &mut self,
        network: &Network,
        settings: &std::sync::Arc<super::Settings>,
    ) -> bool {
        let mut redraw = false;
        for page in self.slots.iter_mut().filter_map(|slot| slot.page.as_mut()) {
            redraw |= page.apply_preferences(network, settings);
        }
        redraw
    }

    pub(super) fn load(
        network: &Network,
        document: &Document,
        url: &Url,
        deadline: Instant,
        cancel: &AtomicBool,
    ) -> Option<Self> {
        let (_, root) = document.walk(Document::ROOT).find(|(_, node)| {
            node.name() == Some("frameset") && node.namespace() == Some(Namespace::Html)
        })?;
        let columns = tracks(root.attribute("cols"));
        let rows = tracks(root.attribute("rows"));
        let base = document_base(document, url);
        let secure = url.scheme() == "https";
        let mut slots = Vec::new();
        for &node in root
            .children
            .iter()
            .filter(|&&id| {
                let node = document.node(id);
                node.name() == Some("frame") && node.namespace() == Some(Namespace::Html)
            })
            .take(MAX_FRAMES.min(columns.len() * rows.len()))
        {
            let element = document.node(node);
            let page = element
                .attribute("src")
                .and_then(|src| resource_address(&base, src))
                .filter(|src| src != url)
                .and_then(|src| network.load_frame(src, url, secure, deadline, cancel).ok());
            slots.push(Slot {
                node,
                page,
                name: element
                    .attribute("name")
                    .filter(|name| !name.is_empty())
                    .map(str::to_owned),
                scroll: !element
                    .attribute("scrolling")
                    .is_some_and(|value| value.eq_ignore_ascii_case("no")),
            });
        }
        let mut frames = Self {
            columns,
            rows,
            slots,
        };
        frames.set_viewport(network.viewport);
        (!frames.slots.is_empty()).then_some(frames)
    }

    pub(super) fn set_viewport(&mut self, viewport: Viewport) {
        let widths = sizes(&self.columns, viewport.width);
        let heights = sizes(&self.rows, viewport.height);
        for (index, slot) in self.slots.iter_mut().enumerate() {
            if let Some(page) = &mut slot.page {
                page.set_viewport(Viewport {
                    width: widths[index % widths.len()],
                    height: heights[index / widths.len()],
                });
            }
        }
    }

    pub(super) fn layout(&self, viewport: Viewport, measure: &mut impl TextMeasurer) -> LayoutPage {
        let widths = sizes(&self.columns, viewport.width);
        let heights = sizes(&self.rows, viewport.height);
        let mut fragments = Vec::new();
        let mut y = 0.0;
        for (row, &height) in self.slots.chunks(widths.len()).zip(&heights) {
            let mut x = 0.0;
            let mut bottom = height;
            let first = fragments.len();
            for (slot, &width) in row.iter().zip(&widths) {
                let child = slot
                    .page
                    .as_ref()
                    .map(|page| page.layout(Viewport { width, height }, measure));
                let (background, mut children, displayed_height) =
                    child.map_or((Color(255, 255, 255, 255), Vec::new(), height), |page| {
                        (
                            page.background,
                            page.fragments,
                            if slot.scroll {
                                page.container.height
                            } else {
                                height
                            },
                        )
                    });
                // Hit testing the outer document stops at its frame element.
                // The selected child document is hit-tested in its own coordinates.
                let mut pending = children.iter_mut().collect::<Vec<_>>();
                while let Some(fragment) = pending.pop() {
                    fragment.node = None;
                    pending.extend(fragment.children.iter_mut());
                }
                let paint = BoxPaint::new(
                    background,
                    Default::default(),
                    [0.0; 4],
                    Color::TRANSPARENT,
                    true,
                );
                fragments.push(Fragment {
                    node: Some(slot.node),
                    generated: None,
                    pointer_events: true,
                    cursor: crate::css::Cursor::Auto,
                    rect: Rect {
                        x,
                        y,
                        width,
                        height: displayed_height,
                    },
                    kind: FragmentKind::Box(paint),
                    children: children.into(),
                });
                bottom = bottom.max(displayed_height);
                x += width;
            }
            for (fragment, slot) in fragments[first..].iter_mut().zip(row) {
                if slot.scroll {
                    fragment.rect.height = bottom;
                }
            }
            y += bottom;
        }
        LayoutPage {
            viewport_scroll: crate::layout::ViewportScroll::new(viewport.width),
            container: Rect {
                width: viewport.width,
                height: y.max(viewport.height),
                ..Rect::default()
            },
            background: Color(255, 255, 255, 255),
            fragments,
            grid_tracks: Default::default(),
        }
    }
}

impl Page {
    pub(crate) fn has_frames(&self) -> bool {
        self.frames.is_some() || !self.inline_frames.is_empty()
    }

    pub(crate) fn link_at(
        &self,
        layout: &LayoutPage,
        viewport: Viewport,
        point: (f64, f64),
        measure: &mut impl TextMeasurer,
    ) -> Option<(Url, Url)> {
        let (node, [x, y]) = layout.node_hit_at(point.0, point.1)?;
        if let Some(frames) = &self.frames {
            let (index, slot) = frames
                .slots
                .iter()
                .enumerate()
                .find(|(_, slot)| slot.node == node)?;
            let rect = layout.box_rect(node)?;
            let child = slot.page.as_ref()?;
            let viewport = Viewport {
                width: rect.width,
                height: sizes(&frames.rows, viewport.height)[index / frames.columns.len()],
            };
            let child_layout = child.layout(viewport, measure);
            return child.link_at(&child_layout, viewport, (x - rect.x, y - rect.y), measure);
        }
        if let Some(link) = self.inline_link_at(layout, node, (x, y), measure) {
            return Some(link);
        }
        self.link(node).map(|url| (url, self.script_url().clone()))
    }

    /// Dispatches one pointer click at a viewport coordinate for the headless
    /// drivers, descending into inline and grid frames like the desktop shell.
    pub fn click_at(
        &mut self,
        network: &Network,
        viewport: Viewport,
        point: (f64, f64),
        cancel: &AtomicBool,
        measure: &mut impl TextMeasurer,
    ) -> Result<(), LoadError> {
        let (layout, _) = self.render_layout(viewport, measure, 1.0);
        let [left, top] = layout.viewport_scroll.position;
        let input = PointerClick {
            viewport_point: Some([point.0 - left, point.1 - top]),
            ..Default::default()
        };
        let mut handled = false;
        if self.has_frames() {
            handled = self
                .activate_frame(network, &layout, viewport, point, input, cancel, measure)?
                .is_some();
        }
        if !handled && let Some(id) = layout.node_at(point.0, point.1) {
            if self.scripts().pointer_click(id, input).unwrap_or(false) && self.link(id).is_none() {
                let doc = self.document();
                let details = std::iter::once(id)
                    .chain(crate::html::forms::ancestors(doc, id))
                    .find_map(|n| crate::html::forms::details_for_summary(doc, n));
                if let Some(details) = details {
                    self.scripts().toggle_details(details);
                }
            }
        }
        Ok(())
    }

    pub(crate) fn activate_frame(
        &mut self,
        network: &Network,
        layout: &LayoutPage,
        viewport: Viewport,
        point: (f64, f64),
        input: PointerClick,
        cancel: &AtomicBool,
        measure: &mut impl TextMeasurer,
    ) -> Result<Option<FrameNavigation>, LoadError> {
        let Some(frames) = &mut self.frames else {
            return self.activate_inline(layout, point, input, cancel, measure);
        };
        let (x, y) = point;
        let Some(frame_node) = layout.node_at(x, y) else {
            return Ok(Some(FrameNavigation::Stay));
        };
        let Some(index) = frames.slots.iter().position(|slot| slot.node == frame_node) else {
            return Ok(Some(FrameNavigation::Stay));
        };
        let rect = layout.box_rect(frame_node).expect("frame marker has a box");
        let height = sizes(&frames.rows, viewport.height)[index / frames.columns.len()];
        let child_viewport = Viewport {
            width: rect.width,
            height,
        };
        let Some(child) = &mut frames.slots[index].page else {
            return Ok(Some(FrameNavigation::Stay));
        };
        let child_layout = child.layout(child_viewport, measure);
        let Some(node) = child_layout.node_at(x - rect.x, y - rect.y) else {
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
            return Ok(Some(FrameNavigation::Stay));
        }
        let Some(link) = child.link_target(target) else {
            return Ok(Some(FrameNavigation::Stay));
        };
        let source = child.url.clone();
        let url = link.url;
        let modified = input.middle || input.control || input.meta;
        if modified || link.new_context {
            return Ok(Some(FrameNavigation::NewTab {
                url,
                source,
                foreground: !modified || input.shift,
            }));
        }
        let target = link.target.map(str::to_owned);
        if url.scheme() == "hayate"
            || target.as_deref().is_some_and(|target| {
                target.eq_ignore_ascii_case("_top") || target.eq_ignore_ascii_case("_parent")
            })
        {
            return Ok(Some(FrameNavigation::Top { url, source }));
        }
        if url.origin() != self.url.origin() {
            return Ok(Some(FrameNavigation::NewTab {
                url,
                source,
                foreground: true,
            }));
        }
        let target = target
            .as_deref()
            .filter(|target| !target.is_empty() && !target.eq_ignore_ascii_case("_self"));
        let destination = match target {
            Some(target) => {
                let Some(destination) = frames
                    .slots
                    .iter()
                    .position(|slot| slot.name.as_deref() == Some(target))
                else {
                    return Ok(Some(FrameNavigation::NewTab {
                        url,
                        source,
                        foreground: true,
                    }));
                };
                destination
            }
            None => index,
        };
        let mut page = network.load_frame(
            url,
            &source,
            self.url.scheme() == "https",
            Instant::now() + Duration::from_secs(20),
            cancel,
        )?;
        let widths = sizes(&frames.columns, viewport.width);
        let heights = sizes(&frames.rows, viewport.height);
        page.set_viewport(Viewport {
            width: widths[destination % widths.len()],
            height: heights[destination / widths.len()],
        });
        frames.slots[destination].page = Some(page);
        Ok(Some(FrameNavigation::Stay))
    }
}

#[derive(Clone, Copy)]
enum Track {
    Pixels(f64),
    Percent(f64),
    Star(f64),
}

fn tracks(value: Option<&str>) -> Vec<Track> {
    value
        .unwrap_or("*")
        .split(',')
        .take(MAX_FRAMES)
        .map(|track| {
            let track = track.trim();
            let number = |text: &str| text.trim().parse::<u32>().ok().map(f64::from);
            if let Some(value) = track.strip_suffix('%') {
                Track::Percent(number(value).unwrap_or(0.0) / 100.0)
            } else if let Some(value) = track.strip_suffix('*') {
                Track::Star(number(value).unwrap_or(1.0).max(1.0))
            } else {
                number(track).map_or(Track::Star(1.0), Track::Pixels)
            }
        })
        .collect()
}

fn sizes(tracks: &[Track], extent: f64) -> Vec<f64> {
    let extent = if extent.is_finite() {
        extent.clamp(1.0, 16384.0)
    } else {
        1.0
    };
    let mut auto = 0.0;
    let mut sizes = tracks
        .iter()
        .map(|track| match *track {
            Track::Pixels(n) => n,
            Track::Percent(n) => n * extent,
            Track::Star(n) => {
                auto += n;
                0.0
            }
        })
        .collect::<Vec<_>>();
    let assigned: f64 = sizes.iter().sum();
    if assigned > extent || (auto == 0.0 && assigned > 0.0) {
        for size in &mut sizes {
            *size *= extent / assigned;
        }
    } else if auto > 0.0 {
        let remaining = extent - assigned;
        for (size, track) in sizes.iter_mut().zip(tracks) {
            if let Track::Star(weight) = track {
                *size = remaining * weight / auto;
            }
        }
    } else {
        let count = sizes.len();
        sizes.fill(extent / count as f64);
    }
    sizes
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        thread,
    };

    #[test]
    fn a_menu_link_changes_only_the_named_frame() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = Url::parse(&format!("http://{}/", server.local_addr().unwrap())).unwrap();
        let handler = thread::spawn(move || {
            let (mut socket, _) = server.accept().unwrap();
            let mut request = BufReader::new(&mut socket);
            let mut line = String::new();
            request.read_line(&mut line).unwrap();
            assert!(line.starts_with("GET /next "));
            while !line.is_empty() && line != "\r\n" {
                line.clear();
                request.read_line(&mut line).unwrap();
            }
            let body = "<p>Next page</p>";
            write!(
                socket,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        });
        let mut page = Page::internal(
            url.clone(),
            "<frameset cols='1*,3*'><frame name='menu'><frame name='right'></frameset>".into(),
        );
        let frame_nodes = page
            .document()
            .walk(Document::ROOT)
            .filter_map(|(id, node)| (node.name() == Some("frame")).then_some(id))
            .collect::<Vec<_>>();
        page.frames = Some(Frames {
            columns: tracks(Some("1*,3*")),
            rows: tracks(None),
            slots: vec![
                Slot {
                    node: frame_nodes[0],
                    name: Some("menu".into()),
                    scroll: true,
                    page: Some(Page::internal(
                        url.join("menu").unwrap(),
                        "<a href='/next' target='right'>Next</a>".into(),
                    )),
                },
                Slot {
                    node: frame_nodes[1],
                    name: Some("right".into()),
                    scroll: true,
                    page: Some(Page::internal(
                        url.join("previous").unwrap(),
                        "<p>Previous page</p>".into(),
                    )),
                },
            ],
        });
        let viewport = Viewport {
            width: 400.0,
            height: 250.0,
        };
        let mut measure = crate::raster::RasterMeasurer::new().unwrap();
        let layout = page.layout(viewport, &mut measure);
        let (hit, _) = layout.fragments().find(|(_, fragment)| {
            matches!(&fragment.kind, FragmentKind::Text(text) if text.text == "Next")
        }).unwrap();
        let result = page
            .activate_frame(
                &Network::default(),
                &layout,
                viewport,
                (hit.x + hit.width / 2.0, hit.y + hit.height / 2.0),
                PointerClick::default(),
                &AtomicBool::new(false),
                &mut measure,
            )
            .unwrap();
        assert!(matches!(result, Some(FrameNavigation::Stay)));
        assert_eq!(page.url().path(), "/");
        let slots = &page.frames.as_ref().unwrap().slots;
        assert_eq!(slots[0].page.as_ref().unwrap().url().path(), "/menu");
        assert_eq!(slots[1].page.as_ref().unwrap().url().path(), "/next");
        handler.join().unwrap();
    }
}
