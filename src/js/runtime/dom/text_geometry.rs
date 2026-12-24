//! Client rectangles of parts of text nodes, for Range and caret positions.
use super::{Document, NodeId, NodeKind, Realm, RuntimeResult, Value};
use crate::{
    css::Font,
    hash::HashMap,
    layout::{FragmentKind, LayoutPage, Rect},
};

/// One painted piece of a text node, in layout coordinates.
pub(super) struct TextRun {
    rect: Rect,
    text: String,
    font: Font,
}

/// A painted character: its byte range in the run and the UTF-16 range of
/// the text node that it stands for.
struct Unit {
    bytes: [usize; 2],
    source: [usize; 2],
}

/// Match the painted runs with the characters of their text node. Collapsed
/// white space has no painted counterpart, and transformed text may differ
/// in case or length.
fn align(data: &str, runs: &[TextRun]) -> Vec<Vec<Unit>> {
    let space = |character: char| matches!(character, ' ' | '\t' | '\n' | '\r' | '\u{c}');
    let mut source = data.chars().peekable();
    let mut offset = 0;
    runs.iter()
        .map(|run| {
            run.text
                .char_indices()
                .map(|(byte, painted)| {
                    let mut taken = [offset, offset];
                    let take = if painted == ' ' {
                        source
                            .peek()
                            .is_some_and(|&next| space(next) || next == '\u{a0}')
                    } else {
                        while let Some(skipped) =
                            source.next_if(|&next| space(next) || next == '\u{ad}')
                        {
                            offset += skipped.len_utf16();
                        }
                        taken = [offset, offset];
                        // An automatic hyphen ends its run without being text.
                        let hyphen = matches!(painted, '-' | '\u{2010}')
                            && byte + painted.len_utf8() == run.text.len()
                            && source.peek() != Some(&painted);
                        !hyphen
                    };
                    if take && let Some(character) = source.next() {
                        offset += character.len_utf16();
                        taken[1] = offset;
                    }
                    Unit {
                        bytes: [byte, byte + painted.len_utf8()],
                        source: taken,
                    }
                })
                .collect()
        })
        .collect()
}

fn text_runs(layout: &LayoutPage) -> HashMap<NodeId, Vec<TextRun>> {
    let mut texts = HashMap::<NodeId, Vec<TextRun>>::default();
    for (rect, fragment) in layout.fragments() {
        if let (Some(node), FragmentKind::Text(text)) = (fragment.node, &fragment.kind) {
            let [ascent, descent] = text.font_bounds;
            texts.entry(node).or_default().push(TextRun {
                rect: Rect {
                    y: rect.y + text.baseline - ascent,
                    height: ascent + descent,
                    ..rect
                },
                text: text.text.clone(),
                font: text.font.clone(),
            });
        }
    }
    texts
}

impl Realm {
    pub(super) fn rect_list(&mut self, rects: Vec<Rect>) -> RuntimeResult<Value> {
        let mut values = Vec::with_capacity(rects.len());
        for rect in rects {
            values.push(self.layout_rect_value(rect, false)?);
        }
        self.array_values(values.into_iter())
    }

    /// Rectangles of the UTF-16 range `start..end` of a text node, in the
    /// viewport. An empty range gives the position of a caret there.
    pub(super) fn text_client_rects(
        &mut self,
        node: NodeId,
        start: usize,
        end: usize,
    ) -> RuntimeResult<Vec<Rect>> {
        let dom = self.dom.as_ref().unwrap();
        let NodeKind::Text(data) = &dom.document.node(node).kind else {
            return Ok(Vec::new());
        };
        let data = data.clone();
        let Some(parent) = dom.flat_parent(node) else {
            return Ok(Vec::new());
        };
        if self.ensure_frame_layout(node)? {
            return self.client_rects(parent);
        }
        let dom = self.dom.as_ref().unwrap();
        if dom.tree_root(node, true) != Document::ROOT {
            return Ok(Vec::new());
        }
        let viewport = dom.viewport;
        if !self.layout_geometry_current(viewport) || dom.geometry.as_ref().unwrap().texts.is_none()
        {
            let layout = self.measure_geometry(viewport)?;
            self.remember_layout_geometry(&layout, viewport);
            self.dom.as_mut().unwrap().geometry.as_mut().unwrap().texts = Some(text_runs(&layout));
        }
        self.charge(1 + data.len() / 8)?;
        let dom = self.dom.as_mut().unwrap();
        let Some(runs) = dom
            .geometry
            .as_ref()
            .and_then(|geometry| geometry.texts.as_ref()?.get(&node))
        else {
            return Ok(Vec::new());
        };
        let measure = &mut dom.measurement.as_mut().unwrap().text;
        let units = align(&data, runs);
        let mut rects = Vec::new();
        for (run, units) in runs.iter().zip(&units) {
            let (Some(first), Some(last)) = (units.first(), units.last()) else {
                continue;
            };
            if start == end {
                // At a line break the caret belongs to the later line.
                if start < first.source[0] && !rects.is_empty() {
                    break;
                }
                let at = units
                    .iter()
                    .find(|unit| unit.source[1] > start)
                    .map_or(run.text.len(), |unit| unit.bytes[0]);
                let x = if at == 0 {
                    0.0
                } else if at == run.text.len() {
                    run.rect.width
                } else {
                    measure
                        .text_ranges(&run.font, &run.text, 0, at)
                        .last()
                        .map_or(0.0, |range| range.1)
                };
                rects = vec![Rect {
                    x: run.rect.x + x,
                    width: 0.0,
                    ..run.rect
                }];
                if start < last.source[1] {
                    break;
                }
                continue;
            }
            let mut chosen = units
                .iter()
                .filter(|unit| unit.source[1] > start && unit.source[0] < end);
            let Some(from) = chosen.next() else {
                continue;
            };
            let to = chosen.last().unwrap_or(from);
            let (from, to) = (from.bytes[0], to.bytes[1]);
            if from == 0 && to == run.text.len() {
                rects.push(run.rect);
                continue;
            }
            rects.extend(
                measure
                    .text_ranges(&run.font, &run.text, from, to)
                    .into_iter()
                    .map(|(left, right)| Rect {
                        x: run.rect.x + left,
                        width: right - left,
                        ..run.rect
                    }),
            );
        }
        if rects.is_empty() {
            return Ok(rects);
        }
        let matrix = self.client_matrix(parent, true)?;
        // Words of one line are painted separately but form one rectangle.
        let mut joined: Vec<Rect> = Vec::with_capacity(rects.len());
        for rect in rects {
            match joined.last_mut() {
                Some(line)
                    if line.y == rect.y
                        && line.height == rect.height
                        && (line.right() - rect.x).abs() < 0.1 =>
                {
                    line.width = rect.right() - line.x;
                }
                _ => joined.push(rect),
            }
        }
        Ok(joined.into_iter().map(|rect| matrix.bounds(rect)).collect())
    }
}
