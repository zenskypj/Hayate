use std::{ops::Range, sync::Arc};

use crate::{
    html::NodeId,
    layout::{Fragment, FragmentKind, LayoutPage, Rect, TextPaint},
    raster::RasterMeasurer,
};

const MAX_HITS: usize = 5000;

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub(super) struct Result {
    pub query: String,
    pub hits: Arc<[Vec<Rect>]>,
    pub selected: usize,
    pub limited: bool,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct Update {
    pub result: Result,
    pub reveal: bool,
}

#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
pub(super) enum Direction {
    Current,
    Next,
    Previous,
}

impl Result {
    pub(super) fn refresh(&mut self, page: &LayoutPage, clip: Rect, reset: bool) {
        if self.query.is_empty() {
            return;
        }
        let (hits, limited) = Index::new(page, clip).matches(&self.query);
        self.selected = if reset {
            0
        } else {
            self.selected.min(hits.len().saturating_sub(1))
        };
        self.hits = hits.into();
        self.limited = limited;
    }

    pub(super) fn select(&mut self, direction: Direction) {
        if self.hits.is_empty() {
            return;
        }
        let delta = match direction {
            Direction::Current => 0,
            Direction::Next => 1,
            Direction::Previous => self.hits.len() - 1,
        };
        self.selected = (self.selected + delta) % self.hits.len();
    }

    pub(super) fn target(&self) -> Option<Rect> {
        self.hits.get(self.selected)?.first().copied()
    }
}

struct Run<'a> {
    span: Range<usize>,
    text: &'a TextPaint,
    rect: Rect,
    clip: Rect,
    offsets: Vec<(usize, usize)>,
}

impl Run<'_> {
    fn original(&self, offset: usize, is_end: bool) -> usize {
        let offset = offset - self.span.start;
        if self.offsets.is_empty() {
            return offset;
        }
        let boundary = self.offsets.partition_point(|&(folded, _)| folded < offset);
        let (folded, original) = self.offsets[boundary];
        if folded == offset || is_end {
            original
        } else {
            self.offsets[boundary - 1].1
        }
    }

    fn folded(&self, byte: usize) -> usize {
        self.span.start
            + if self.offsets.is_empty() {
                byte
            } else {
                let boundary = self
                    .offsets
                    .partition_point(|&(_, original)| original < byte);
                self.offsets[boundary].0
            }
    }
}

#[derive(Default)]
struct Index<'a> {
    text: String,
    runs: Vec<Run<'a>>,
    selection: Vec<SelectionItem>,
}

enum SelectionItem {
    Text(usize),
    Image { node: NodeId, rect: Rect },
}

impl SelectionItem {
    fn bounds(&self, index: &Index<'_>) -> Option<Rect> {
        match *self {
            Self::Text(run) => {
                let run = &index.runs[run];
                run.text
                    .selectable
                    .then(|| intersect(run.rect, run.clip))
                    .flatten()
            }
            Self::Image { rect, .. } => Some(rect),
        }
    }

    fn len(&self, index: &Index<'_>) -> usize {
        match *self {
            Self::Text(run) => index.runs[run].text.text.len(),
            Self::Image { .. } => 1,
        }
    }
}

impl<'a> Index<'a> {
    fn new(page: &'a LayoutPage, clip: Rect) -> Self {
        let mut index = Self::default();
        for fragment in &page.fragments {
            index.add(fragment, 0.0, 0.0, clip);
        }
        index
    }

    fn separate(&mut self) {
        if !self.text.is_empty() && !self.text.ends_with('\0') {
            self.text.push('\0');
        }
    }

    fn add(&mut self, fragment: &'a Fragment, x: f64, y: f64, clip: Rect) {
        let rect = fragment.rect.offset(x, y);
        match &fragment.kind {
            FragmentKind::Box(style) => {
                self.separate();
                if style.opacity == 0.0 {
                    return;
                }
                let clip = if let Some(bounds) = style.clip_rect {
                    let Some(clip) = intersect(clip, bounds.offset(rect.x, rect.y)) else {
                        return;
                    };
                    clip
                } else {
                    clip
                };
                let child_clip = if style.clip {
                    let [top, right, bottom, left] = style.border_width;
                    let inner = Rect {
                        x: rect.x + left,
                        y: rect.y + top,
                        width: rect.width - left - right,
                        height: rect.height - top - bottom,
                    };
                    let Some(clip) = intersect(clip, inner) else {
                        return;
                    };
                    clip
                } else {
                    clip
                };
                for child in &fragment.children {
                    self.add(child, rect.x, rect.y, child_clip);
                }
                self.separate();
            }
            FragmentKind::Text(text)
                if text.searchable
                    && text.font.size > 0.0
                    && text.color.3 > 0
                    && intersect(rect, clip).is_some() =>
            {
                if text.search_space_before && !self.text.ends_with([' ', '\0']) {
                    self.text.push(' ');
                }
                let start = self.text.len();
                let mut offsets = Vec::new();
                if text.text.is_ascii() {
                    self.text
                        .extend(text.text.chars().map(|ch| ch.to_ascii_lowercase()));
                } else {
                    for (original, ch) in text.text.char_indices() {
                        offsets.push((self.text.len() - start, original));
                        self.text.extend(ch.to_lowercase());
                    }
                    offsets.push((self.text.len() - start, text.text.len()));
                }
                self.selection.push(SelectionItem::Text(self.runs.len()));
                self.runs.push(Run {
                    span: start..self.text.len(),
                    text,
                    rect,
                    clip,
                    offsets,
                });
            }
            FragmentKind::Image(image) if image.visible && image.selectable => {
                self.separate();
                if let (Some(node), Some(rect)) = (fragment.node, intersect(rect, clip)) {
                    self.selection.push(SelectionItem::Image { node, rect });
                }
            }
            _ => self.separate(),
        }
    }

    fn matches(&self, query: &str) -> (Vec<Vec<Rect>>, bool) {
        let query: String = query.chars().flat_map(char::to_lowercase).collect();
        let mut matches = Vec::new();
        let mut cursor = 0;
        let mut raster = RasterMeasurer::new().ok();
        for (start, _) in self.text.match_indices(&query) {
            let end = start + query.len();
            cursor += self.runs[cursor..].partition_point(|run| run.span.end <= start);
            let mut boxes = Vec::new();
            for run in self.runs[cursor..]
                .iter()
                .take_while(|run| run.span.start < end)
            {
                let first = run.original(start.max(run.span.start), false);
                let last = run.original(end.min(run.span.end), true);
                if first == 0 && last == run.text.text.len() {
                    boxes.extend(intersect(run.rect, run.clip));
                } else if let Some(raster) = &mut raster {
                    for (left, right) in
                        raster.text_ranges(&run.text.font, &run.text.text, first, last)
                    {
                        boxes.extend(intersect(
                            Rect {
                                x: run.rect.x + left,
                                width: right - left,
                                ..run.rect
                            },
                            run.clip,
                        ));
                    }
                }
            }
            if !boxes.is_empty() {
                if matches.len() == MAX_HITS {
                    return (matches, true);
                }
                matches.push(boxes);
            }
        }
        (matches, false)
    }
}

fn intersect(a: Rect, b: Rect) -> Option<Rect> {
    let x = a.x.max(b.x);
    let y = a.y.max(b.y);
    let width = a.right().min(b.right()) - x;
    let height = a.bottom().min(b.bottom()) - y;
    (width > 0.0 && height > 0.0).then_some(Rect {
        x,
        y,
        width,
        height,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{css::Viewport, html::parse, layout::layout};

    #[test]
    fn matches_visible_text_across_style_and_wrapping() {
        let document = parse(
            r#"
            <style>body {margin:0;font:18px sans-serif} p {width:72px}</style>
            <p>Be<span>TA</span> OMEGA</p><p>β猫</p>
            <p style="visibility:hidden">hidden secret</p>
            <div style="height:0;overflow:hidden">clipped secret</div>
            <input value="control secret">
        "#,
        );
        let mut measure = RasterMeasurer::new().unwrap();
        let page = layout(
            &document,
            Viewport {
                width: 240.0,
                height: 240.0,
            },
            &mut measure,
        );
        let index = Index::new(&page, page.container);
        let (phrase, limited) = index.matches("beta omega");
        assert!(!limited);
        assert_eq!(phrase.len(), 1);
        assert_eq!(phrase[0].len(), 3);
        assert!(phrase[0][2].y > phrase[0][0].y);
        assert_eq!(index.matches("ΕTA").0.len(), 0);
        assert_eq!(index.matches("Β猫").0.len(), 1);
        assert!(index.matches("secret").0.is_empty());
        let partial = index.matches("eTA").0;
        assert!(partial[0][0].x > phrase[0][0].x);
        assert!(partial[0][0].width < phrase[0][0].width);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct TextPosition {
    run: usize,
    byte: usize,
}

#[derive(Default, serde::Deserialize, serde::Serialize)]
pub(super) struct TextSelection {
    pub text: String,
    pub rects: Vec<Rect>,
    pub image: Option<NodeId>,
}

#[derive(Clone, Copy, serde::Deserialize, serde::Serialize)]
pub(super) enum SelectionUnit {
    Word,
    Paragraph,
}

impl TextPosition {
    pub(super) fn hit(page: &LayoutPage, point: (f64, f64), exact: bool) -> Option<Self> {
        let index = Index::new(page, page.container);
        let (x, y) = point;
        let distance = |value: f64, start: f64, end: f64| (start - value).max(value - end).max(0.0);
        let (run, target, bounds) = index
            .selection
            .iter()
            .enumerate()
            .filter_map(|(i, item)| item.bounds(&index).map(|rect| (i, item, rect)))
            .filter(|(_, _, rect)| !exact || rect.contains(x, y))
            .min_by(|(_, _, a), (_, _, b)| {
                let key = |r: &Rect| (distance(y, r.y, r.bottom()), distance(x, r.x, r.right()));
                let a = key(a);
                let b = key(b);
                a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1))
            })?;
        let byte = match *target {
            SelectionItem::Text(target) => {
                let target = &index.runs[target];
                RasterMeasurer::new().ok()?.text_offset(
                    &target.text.font,
                    &target.text.text,
                    x - target.rect.x,
                )
            }
            SelectionItem::Image { .. } => usize::from(x >= bounds.x + bounds.width / 2.0),
        };
        Some(Self { run, byte })
    }
}

impl TextSelection {
    pub(super) fn unit_at(
        page: &LayoutPage,
        (x, y): (f64, f64),
        unit: SelectionUnit,
    ) -> Option<(TextPosition, Self)> {
        let index = Index::new(page, page.container);
        let run = index.runs.iter().find(|run| {
            run.text.selectable
                && intersect(run.rect, run.clip).is_some_and(|rect| rect.contains(x, y))
        })?;
        let start = index.text[..run.span.start]
            .rfind('\0')
            .map_or(0, |end| end + 1);
        let end = index.text[run.span.end..]
            .find('\0')
            .map_or(index.text.len(), |end| run.span.end + end);
        let range = match unit {
            SelectionUnit::Paragraph => start..end,
            SelectionUnit::Word => {
                let byte = RasterMeasurer::new().ok()?.text_character(
                    &run.text.font,
                    &run.text.text,
                    x - run.rect.x,
                );
                let hit = run.folded(byte).min(run.span.end.saturating_sub(1));
                let range = crate::raster::word_at(&index.text[start..end], hit - start)?;
                start + range.start..start + range.end
            }
        };
        let mut runs = index
            .selection
            .iter()
            .enumerate()
            .filter_map(|(index_id, item)| {
                let SelectionItem::Text(run_id) = *item else {
                    return None;
                };
                let run = &index.runs[run_id];
                (run.text.selectable && run.span.start < range.end && run.span.end > range.start)
                    .then_some((index_id, run))
            });
        let (first_id, first) = runs.next()?;
        let (last_id, last) = runs.next_back().unwrap_or((first_id, first));
        let start = TextPosition {
            run: first_id,
            byte: first.original(range.start.max(first.span.start), false),
        };
        let end = TextPosition {
            run: last_id,
            byte: last.original(range.end.min(last.span.end), true),
        };
        Some((start, Self::extract(&index, start, end)))
    }

    pub(super) fn all(page: &LayoutPage) -> Self {
        let index = Index::new(page, page.container);
        let Some((run, last)) = index.selection.iter().enumerate().next_back() else {
            return Self::default();
        };
        Self::extract(
            &index,
            TextPosition::default(),
            TextPosition {
                run,
                byte: last.len(&index),
            },
        )
    }

    pub(super) fn between(page: &LayoutPage, a: TextPosition, b: TextPosition) -> Self {
        Self::extract(&Index::new(page, page.container), a.min(b), a.max(b))
    }

    fn extract(index: &Index<'_>, start: TextPosition, end: TextPosition) -> Self {
        let mut output = Self::default();
        let mut raster = RasterMeasurer::new().ok();
        let mut previous = None;
        let mut images = 0;
        for (position, item) in index
            .selection
            .iter()
            .enumerate()
            .take(end.run + 1)
            .skip(start.run)
        {
            if output.rects.len() >= 16_384 {
                break;
            }
            let run = match *item {
                SelectionItem::Text(run) => &index.runs[run],
                SelectionItem::Image { node, rect } => {
                    if (position != start.run || start.byte == 0)
                        && (position != end.run || end.byte != 0)
                    {
                        images += 1;
                        output.image = Some(node);
                        output.rects.push(rect);
                    }
                    continue;
                }
            };
            if !run.text.selectable {
                continue;
            }
            let value = run.text.text.as_str();
            let boundary = |index: usize| {
                let mut index = index.min(value.len());
                while !value.is_char_boundary(index) {
                    index -= 1;
                }
                index
            };
            let left = if position == start.run {
                boundary(start.byte)
            } else {
                0
            };
            let right = if position == end.run {
                boundary(end.byte)
            } else {
                value.len()
            };
            if left >= right {
                continue;
            }
            if let Some(last) = previous {
                let separator = &index.text[last..run.span.start];
                if separator.contains('\0') {
                    output.text.push('\n');
                } else if separator.contains(' ') {
                    output.text.push(' ');
                }
            }
            let remaining = (256 * 1024_usize).saturating_sub(output.text.len());
            if remaining == 0 || output.rects.len() >= 16_384 {
                break;
            }
            let right = right.min(boundary(left + remaining));
            output.text.push_str(&value[left..right]);
            previous = Some(run.span.end);
            if left == 0 && right == value.len() {
                output.rects.extend(intersect(run.rect, run.clip));
            } else if let Some(raster) = &mut raster {
                for (left, right) in raster.text_ranges(&run.text.font, value, left, right) {
                    output.rects.extend(intersect(
                        Rect {
                            x: run.rect.x + left,
                            width: right - left,
                            ..run.rect
                        },
                        run.clip,
                    ));
                }
            }
        }
        if images != 1 || !output.text.is_empty() {
            output.image = None;
        }
        output
    }
}

#[cfg(test)]
#[test]
fn selection_ranges_include_images_without_treating_them_as_text() {
    let doc = crate::html::parse(
        r#"<style>body{margin:0}p{margin:0}</style>
        <p>Before</p><img id="picture" width="30" height="10"><p>After</p>"#,
    );
    let node = doc.element_by_id("picture").unwrap();
    let mut resources = crate::resources::Resources::default();
    resources.images.insert(
        node,
        Arc::new(crate::resources::RasterImage::transparent(30, 10).unwrap()),
    );
    let page = crate::layout::layout_with_resources(
        &doc,
        &resources,
        crate::css::Viewport::default(),
        &mut RasterMeasurer::new().unwrap(),
    );
    let (rect, _) = page
        .fragments()
        .find(|(_, fragment)| matches!(fragment.kind, FragmentKind::Image(_)))
        .unwrap();
    let start = TextPosition::hit(&page, (rect.x + 2.0, rect.y + 2.0), true).unwrap();
    let end = TextPosition::hit(&page, (rect.right() - 2.0, rect.y + 2.0), true).unwrap();
    let image = TextSelection::between(&page, start, end);
    assert_eq!(image.image, Some(node));
    assert!(image.text.is_empty());
    let all = TextSelection::all(&page);
    assert_eq!(all.text, "Before\nAfter");
    assert!(all.rects.iter().any(|item| *item == rect));
}

#[cfg(test)]
#[test]
fn selection_keeps_unicode_and_inline_spacing_and_excludes_nonselectable_text() {
    let page = crate::layout::layout(
        &crate::html::parse(
            r#"
            <style>body{margin:0}p{margin:0} .locked{user-select:none}</style>
            <p>日<span>本</span> 語</p><p class=locked>private</p><p>Tail</p>
        "#,
        ),
        crate::css::Viewport::default(),
        &mut RasterMeasurer::new().unwrap(),
    );
    let index = Index::new(&page, page.container);
    let first = &index.runs[0];
    let point = (first.rect.x + 1.0, first.rect.y + first.rect.height / 2.0);
    let start = TextPosition::hit(&page, point, true).unwrap();
    let selection = TextSelection::between(&page, TextPosition { run: 1, byte: 3 }, start);
    assert_eq!(selection.text, "日本");
    assert_eq!(selection.rects.len(), 2);
    let all = TextSelection::all(&page);
    assert_eq!(all.text, "日本 語\nTail");
}

#[cfg(test)]
#[test]
fn multi_click_selection_uses_whole_words_and_paragraphs() {
    let page = crate::layout::layout(
        &crate::html::parse(
            r#"<style>body{margin:0}p{margin:0;width:140px} .locked{user-select:none}</style>
            <p>Read the café and <span>inter</span><em>national</em> notes.</p>
            <p class=locked>Private</p><p>Following paragraph.</p>"#,
        ),
        crate::css::Viewport::default(),
        &mut RasterMeasurer::new().unwrap(),
    );
    let index = Index::new(&page, page.container);
    let point = |text| {
        let run = index.runs.iter().find(|run| run.text.text == text).unwrap();
        (
            run.rect.x + run.rect.width / 2.0,
            run.rect.y + run.rect.height / 2.0,
        )
    };
    for (text, expected) in [("café", "café"), ("inter", "international")] {
        let (_, selection) =
            TextSelection::unit_at(&page, point(text), SelectionUnit::Word).unwrap();
        assert_eq!(selection.text, expected);
        assert!(!selection.rects.is_empty());
    }
    let (_, paragraph) =
        TextSelection::unit_at(&page, point("inter"), SelectionUnit::Paragraph).unwrap();
    assert_eq!(paragraph.text, "Read the café and international notes.");
    assert!(TextSelection::unit_at(&page, point("Private"), SelectionUnit::Word).is_none());
}
