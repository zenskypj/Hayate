use crate::{
    css::{Border, Color, Display},
    html::{NodeId, NodeKind},
};

use super::{
    BoxPaint, Content, Engine, Fragment, FragmentKind, Intrinsic, Rect, Space, TextMeasurer,
    inline::{Inline, last_baseline},
};

struct Segment {
    base: Vec<NodeId>,
    annotation: Option<NodeId>,
}

impl<M: TextMeasurer> Engine<'_, M> {
    fn ruby_segments(&self, id: NodeId) -> Vec<Segment> {
        let mut segments = Vec::new();
        let mut base = Vec::new();
        for child in self.children(id) {
            if self.style(child).display == Display::RubyText {
                segments.push(Segment {
                    base: std::mem::take(&mut base),
                    annotation: Some(child),
                });
            } else {
                base.push(child);
            }
        }
        if !base.is_empty() {
            segments.push(Segment {
                base,
                annotation: None,
            });
        }
        segments
    }

    pub(super) fn ruby_intrinsic(&mut self, id: NodeId, depth: usize) -> Intrinsic {
        let mut minimum = 0.0_f64;
        let mut preferred = 0.0;
        for segment in self.ruby_segments(id) {
            let mut base_minimum = 0.0_f64;
            let mut base_width = 0.0;
            for child in segment.base {
                let size = self.intrinsic(child, depth);
                base_minimum = base_minimum.max(size.min);
                base_width += size.max;
            }
            if let Some(annotation) = segment.annotation {
                let width = base_width.max(self.intrinsic(annotation, depth).max);
                minimum = minimum.max(width);
                preferred += width;
            } else {
                minimum = minimum.max(base_minimum);
                preferred += base_width;
            }
        }
        Intrinsic::new(minimum, preferred)
    }

    pub(super) fn ruby_inline(
        &mut self,
        id: NodeId,
        line: &mut Inline,
        space: Space,
        depth: usize,
    ) {
        let style = self.style(id);
        for segment in self.ruby_segments(id) {
            let Some(annotation) = segment.annotation else {
                self.ruby_run(&segment.base, line, space, depth);
                continue;
            };
            let mut base = Inline::new(f64::INFINITY, style.clone());
            self.ruby_run(&segment.base, &mut base, space, depth);
            let mut reading = Inline::new(f64::INFINITY, self.style(annotation));
            self.ruby_run(&[annotation], &mut reading, space, depth);
            let base_content = base.take(self.measure);
            let reading_content = reading.take(self.measure);
            line.positioned.append(&mut base.positioned);
            line.positioned.append(&mut reading.positioned);
            let (base, reading) = (base_content, reading_content);
            let base_width = inline_width(&base);
            let reading_width = inline_width(&reading);
            let width = base_width.max(reading_width);
            let height = reading.height + base.height;
            let baseline = reading.height
                + base
                    .fragments
                    .iter()
                    .rev()
                    .find_map(|fragment| {
                        last_baseline(fragment).map(|baseline| fragment.rect.y + baseline)
                    })
                    .unwrap_or(base.height);
            let mut children = reading
                .fragments
                .into_iter()
                .map(|mut fragment| {
                    fragment.rect.x += (width - reading_width) / 2.0;
                    fragment
                })
                .chain(base.fragments.into_iter().map(|mut fragment| {
                    fragment.rect = fragment
                        .rect
                        .offset((width - base_width) / 2.0, reading.height);
                    fragment
                }))
                .collect::<Vec<_>>();
            self.settle(&mut children);
            let ruby = Fragment {
                node: style.visible.then_some(id),
                generated: None,
                pointer_events: style.pointer_events,
                cursor: style.cursor,
                rect: Rect {
                    width,
                    height,
                    ..Rect::default()
                },
                kind: FragmentKind::Box(BoxPaint::new(
                    Color::TRANSPARENT,
                    [Border::default(); 4],
                    [0.0; 4],
                    style.color,
                    false,
                )),
                children: children.into(),
            };
            line.atomic_piece(ruby, [0.0; 4], baseline, self.measure);
        }
    }

    fn ruby_run(&mut self, nodes: &[NodeId], line: &mut Inline, space: Space, depth: usize) {
        for &child in nodes {
            match &self.document.node(child).kind {
                NodeKind::Text(text) => {
                    line.text(
                        child,
                        self.document.display_text(child, text),
                        self.style(child),
                        self.measure,
                    );
                }
                NodeKind::Element { .. } => {
                    self.inline_children(child, line, space, depth);
                }
                _ => {}
            }
        }
    }
}

fn inline_width(content: &Content) -> f64 {
    content
        .fragments
        .iter()
        .map(|fragment| fragment.rect.right())
        .fold(0.0, f64::max)
}
