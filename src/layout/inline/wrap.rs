//! CSS Text 4 § text-wrap-style. Short headings can afford a second
//! choice of breaks. Keep the actual containing block for alignment,
//! percentages and floats, and only change the available wrapping width.
use super::{ComputedStyle, Inline, Line, NodeId, Rc, TextMeasurer, WhiteSpace, bidi};

struct Run {
    node: NodeId,
    text: Box<str>,
    style: Rc<ComputedStyle>,
    scope: Option<Rc<bidi::Scope>>,
}

#[derive(Default)]
pub(super) struct Paragraph {
    runs: Vec<Run>,
    bytes: usize,
    start: usize,
    after_break: bool,
}

impl Paragraph {
    const MAX_BYTES: usize = 4096;

    pub(super) fn new(style: &ComputedStyle, width: f64) -> Option<Box<Self>> {
        (width.is_finite()
            && width > 0.
            && !style.white_space.nowrap()
            && matches!(
                style.text_wrap_style(),
                "balance" | "pretty" | "avoid-orphans"
            ))
        .then(Box::default)
    }

    pub(super) fn record(
        &mut self,
        node: NodeId,
        text: &str,
        style: &Rc<ComputedStyle>,
        scope: &Option<Rc<bidi::Scope>>,
    ) {
        if self.bytes > Self::MAX_BYTES {
            return;
        }
        // Keep work bounded even for a large document inheriting balance.
        self.bytes = self.bytes.saturating_add(text.len() + 1);
        if self.bytes > Self::MAX_BYTES
            || self.runs.len() >= 128
            || !matches!(style.white_space, WhiteSpace::Normal | WhiteSpace::NoWrap)
        {
            self.bytes = Self::MAX_BYTES + 1;
            self.runs.clear();
            return;
        }
        self.runs.push(Run {
            node,
            text: text.into(),
            style: Rc::clone(style),
            scope: scope.clone(),
        });
    }

    fn apply(&self, line: &mut Inline, measure: &mut impl TextMeasurer, forced: bool) {
        let lines = &line.lines[self.start..];
        let count = lines.len();
        if self.runs.is_empty()
            || !(2..=6).contains(&count)
            || lines
                .iter()
                .any(|l| l.remaining < -super::super::LAYOUT_EPSILON)
            || line
                .parent
                .line_clamp
                .or(line.parent.legacy_line_clamp)
                .is_some_and(|max| max < line.lines.len())
        {
            return;
        }
        let balance = line.parent.text_wrap_style() == "balance";
        let tail = lines.last().unwrap();
        if !balance && tail.used > tail.width * 0.25 {
            return;
        }
        let score = |group: &[Line]| {
            let average = group.iter().map(|l| l.remaining).sum::<f64>() / count as f64;
            group
                .iter()
                .map(|l| (l.remaining - average).powi(2))
                .sum::<f64>()
        };
        let mut best = score(lines);
        if best < 0.01 {
            return;
        }
        let start = lines[0].start;
        let y = self
            .start
            .checked_sub(1)
            .map_or(0., |i| line.lines[i].bottom);
        let mut low = 0.;
        let mut high = lines.iter().map(|l| l.remaining).fold(0., f64::max);
        let mut chosen = None;
        for _ in 0..10 {
            if high - low < 0.1 {
                break;
            }
            let inset = (low + high) / 2.;
            let mut trial = Inline::new(line.width, Rc::clone(&line.parent));
            trial.paragraph = None;
            trial.wrap_inset = inset;
            trial.origin = line.origin;
            trial.y = y;
            trial.indent_line = !self.after_break || line.parent.text_indent.each_line;
            trial.search_space = self.after_break;
            trial.omit_strut = line.omit_strut;
            std::mem::swap(&mut trial.exclusions, &mut line.exclusions);
            for run in &self.runs {
                trial.scope.clone_from(&run.scope);
                trial.text(run.node, &run.text, Rc::clone(&run.style), measure);
                if trial.lines.len() >= count {
                    break;
                }
            }
            let exceeded = trial.lines.len() >= count;
            trial.flush(forced, true, measure);
            std::mem::swap(&mut trial.exclusions, &mut line.exclusions);
            if exceeded
                || trial.lines.len() != count
                || trial.lines.iter().any(|l| l.remaining < -0.01)
            {
                high = inset;
                continue;
            }
            low = inset;
            let score = score(&trial.lines);
            if score < best && (balance || trial.lines.last().unwrap().used > tail.used) {
                best = score;
                chosen = Some(trial);
                if !balance || best < 0.01 {
                    break;
                }
            }
        }
        if let Some(trial) = chosen {
            line.fragments.truncate(start);
            line.fragments.extend(trial.fragments);
            line.lines.truncate(self.start);
            line.lines.extend(trial.lines.into_iter().map(|mut l| {
                l.start += start;
                l.end += start;
                l
            }));
            line.y = trial.y;
        }
    }
}

impl Inline {
    pub(super) fn rewrap(&mut self, measure: &mut impl TextMeasurer, forced: bool) {
        let Some(mut paragraph) = self.paragraph.take() else {
            return;
        };
        paragraph.apply(self, measure, forced);
        paragraph.runs.clear();
        paragraph.bytes = 0;
        paragraph.after_break = forced;
        paragraph.start = if forced { self.lines.len() } else { 0 };
        self.paragraph = Some(paragraph);
    }
}
