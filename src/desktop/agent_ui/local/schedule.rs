//! Allocate an exact integer minute budget. Edits are applied to a copy so
//! impossible constraints leave the last working plan available for correction.
use super::*;
use regex::Regex;
use std::sync::LazyLock;
#[derive(Clone, Default, Debug)]
pub(super) struct Schedule {
    items: Vec<String>,
    minutes: usize,
    priority: Option<usize>,
    pause: Option<usize>,
    start: Option<usize>,
}
fn clock(h: &str, m: &str) -> Option<usize> {
    let (h, m) = (h.parse::<usize>().ok()?, m.parse::<usize>().ok()?);
    (h < 24 && m < 60).then(|| h * 60 + m)
}
fn time(t: usize) -> String {
    format!(
        "{}{:02}:{:02}",
        if t >= 1440 { "翌日 " } else { "" },
        t / 60 % 24,
        t % 60
    )
}
fn tasks(raw: &str) -> Vec<String> {
    let mut result = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '「' | '『' => quoted = true,
            '」' | '』' => quoted = false,
            '、' | ',' | '・' | 'と'
                if !quoted
                    && (c != 'と'
                        || !current.ends_with('ま')
                            && !chars
                                .peek()
                                .is_some_and(|c| matches!(c, 'め' | 'り' | 'こ' | 'き'))) =>
            {
                if !current.trim().is_empty() {
                    result.push(current.trim().to_owned());
                }
                current.clear();
            }
            _ => current.push(c),
        }
    }
    if !current.trim().is_empty() {
        result.push(current.trim().to_owned())
    }
    result
}
impl Schedule {
    pub(super) fn active(&self) -> bool {
        !self.items.is_empty()
    }
    pub(super) fn prompts(&self) -> Vec<String> {
        if !self.active() {
            return Vec::new();
        }
        let mut p = vec![
            "あと10分延ばして".into(),
            "予定を見せて".into(),
            "開始は14:00".into(),
        ];
        if self.items.len() > 1 {
            p.push("休憩は5分にして".into());
            p.push("均等にして".into());
            for task in &self.items {
                p.push(format!("{task}を優先して"))
            }
        }
        p
    }
    pub(super) fn reply(&mut self, input: &str) -> Option<String> {
        static DURATION: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
            r"^(?:あと|残り|今から)?([0-9]{1,3}|[一二三四五六七八九十]{1,3})(分|時間)(?:間)?(?:で|の|だけ)(.{1,120}?)(?:の計画を立てて|の予定を組んで|の時間割を作って|のスケジュールを組んで|をしたい|したい|を終わらせたい|を進めたい|に時間を振り分けて)$"
        ).unwrap()
        });
        static RANGE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
            r"^([0-9]{1,2}):([0-9]{2})から([0-9]{1,2}):([0-9]{2})まで(?:に|で)?(.{1,120}?)(?:の計画を立てて|の予定を組んで|をしたい|したい|を終わらせたい|を進めたい|を割り振って)$"
        ).unwrap()
        });
        static CHANGE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
            r"^(?:それを|じゃあ|やっぱり|やっぱ|今度は|合計|全部で)?(?:あと|さらに)?([0-9]{1,3})(分|時間)(?:間)?(?:にして|でお願い|なら|に変更して|延ばして|短くして|しかない|だったら|だと|で)$"
        ).unwrap()
        });
        static START: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"^(?:開始は|開始を|開始時間を)?([0-9]{1,2}):([0-9]{2})(?:から|にして|開始|から始めて)?$").unwrap()
        });
        static PAUSE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"^(?:休憩|休み|休憩時間)(?:を|は)?([0-9]{1,2})分(?:ずつ)?(?:にして|入れて|に変更して)?$").unwrap()
        });
        let input = input.trim_end_matches(['。', '！', '!', '？', '?']);
        let mut plan = self.clone();
        if let Some(m) = DURATION.captures(input) {
            plan = Self {
                items: tasks(&m[3]),
                minutes: number(&m[1])? * if &m[2] == "時間" { 60 } else { 1 },
                ..Default::default()
            };
        } else if let Some(m) = RANGE.captures(input) {
            let start = clock(&m[1], &m[2])?;
            let end = clock(&m[3], &m[4])?;
            plan = Self {
                items: tasks(&m[5]),
                start: Some(start),
                minutes: (1440 + end - start) % 1440,
                ..Default::default()
            };
        } else if !self.active() {
            return None;
        } else if let Some(m) = CHANGE.captures(input) {
            let delta = number(&m[1])? * if &m[2] == "時間" { 60 } else { 1 };
            plan.minutes = if input.ends_with("短くして") {
                plan.minutes.saturating_sub(delta)
            } else if input.ends_with("延ばして") {
                plan.minutes + delta
            } else {
                delta
            };
        } else if let Some(m) = PAUSE.captures(input) {
            if plan.items.len() < 2 {
                return Some("作業を追加すると、作業の間に休憩を入れられます。".into());
            }
            plan.pause = Some(m[1].parse().ok()?);
        } else if let Some(m) = START.captures(input) {
            plan.start = Some(clock(&m[1], &m[2])?);
        } else if let Some(item) = input
            .strip_suffix("を優先して")
            .or_else(|| input.strip_suffix("を優先"))
        {
            let Some(i) = plan.items.iter().position(|v| folded(v) == folded(item)) else {
                return Some("予定にある作業名を指定してください。".into());
            };
            plan.priority = Some(i)
        } else if let Some(item) = input.strip_suffix("を予定に追加して") {
            if item.is_empty() || item.chars().count() > 40 {
                return Some("1〜40文字の作業名を指定してください。".into());
            }
            plan.items.push(item.to_owned())
        } else if let Some(item) = input.strip_suffix("を予定から外して") {
            let i = plan.items.iter().position(|v| folded(v) == folded(item))?;
            plan.items.remove(i);
            plan.priority = plan
                .priority
                .and_then(|p| (i != p).then(|| if p > i { p - 1 } else { p }));
        } else {
            match input {
                "半分の時間で" | "時間を半分にして" => plan.minutes /= 2,
                "倍の時間で" | "時間を倍にして" => plan.minutes *= 2,
                "均等にして" | "同じ時間にして" | "優先を解除して" => {
                    plan.priority = None
                }
                "休憩なしで" | "休憩をなくして" => plan.pause = Some(0),
                "予定を見せて" | "さっきの計画を見せて" => {}
                "予定をリセット" => {
                    *self = Self::default();
                    return Some("会話中の時間配分をリセットしました。".into());
                }
                _ => return None,
            }
        }
        if !(5..=480).contains(&plan.minutes) {
            return Some("合計時間は5分から8時間で指定してください。".into());
        }
        if !(1..=8).contains(&plan.items.len()) {
            return Some("作業は1〜8件で指定してください。".into());
        }
        if plan
            .items
            .iter()
            .map(|s| folded(s))
            .collect::<std::collections::HashSet<_>>()
            .len()
            != plan.items.len()
        {
            return Some("同じ作業名が複数あります。区別できる名前を付けてください。".into());
        }
        let Some(answer) = plan.render() else {
            return Some(
                "休憩を含めると時間が足りません。休憩を短くするか、全体の時間を延ばしてください。"
                    .into(),
            );
        };
        *self = plan;
        Some(answer)
    }
    fn render(&self) -> Option<String> {
        let mut cursor = self.start.unwrap_or(0);
        let mut lines = Vec::new();
        let mut block = |name: &str, n: usize| {
            let first = cursor;
            cursor += n;
            if n == 0 {
                return;
            }
            let span = if self.start.is_some() {
                format!("{}〜{}", time(first), time(cursor))
            } else {
                format!("{first}〜{cursor}分")
            };
            lines.push(format!("{span}　{name}（{n}分）"))
        };
        let total = self.minutes;
        if self.items.len() == 1 {
            let prep = (total / 10).clamp(1, 10);
            let check = (total / 6).clamp(1, 20);
            block("ゴールを一つ決める", prep);
            let mut work = total - prep - check;
            while work > 50 {
                block(&self.items[0], 40);
                block("休憩", 5);
                work -= 45;
            }
            block(&self.items[0], work);
            block("見直しと次の一歩のメモ", check)
        } else {
            let count = self.items.len();
            let pause = self
                .pause
                .unwrap_or(if total >= count * 25 { 5 } else { 0 });
            let mut remaining = total.checked_sub((count - 1) * pause)?;
            let mut weights = count + usize::from(self.priority.is_some());
            if remaining < weights {
                return None;
            }
            for (i, item) in self.items.iter().enumerate() {
                if i > 0 {
                    block("休憩", pause)
                }
                let w = if self.priority == Some(i) { 2 } else { 1 };
                let minutes = (remaining * w + weights / 2) / weights;
                block(item, minutes);
                remaining -= minutes;
                weights -= w;
            }
        }
        debug_assert_eq!(cursor, self.start.unwrap_or(0) + total);
        let tip = if self.items.len() == 1 {
            let task = &self.items[0];
            if task.contains("勉強") || task.contains("復習") || task.contains("学習") {
                "まず何も見ずに思い出して、わからなかった部分を教材で確かめましょう。"
            } else if task.contains("資料") || task.contains("文章") || task.contains("レポート")
            {
                "結論を一文で書き、根拠と具体例を一つずつ加えてみましょう。"
            } else if task.contains("掃除") || task.contains("片付け") {
                "場所を一か所に絞り、残す物と移動する物を分けましょう。"
            } else if task.contains("読書") || task.contains("読む") {
                "知りたいことを一つ決め、答えを探しながら読んでみましょう。"
            } else {
                "「読書を予定に追加して」のように、作業を追加できます。"
            }
        } else {
            "「休憩は5分にして」「均等にして」で調整できます。"
        };
        Some(format!(
            "時間配分の案（合計{total}分）\n{}\n\n{tip}",
            lines.join("\n")
        ))
    }
}

#[test]
fn precise_allocation_and_corrections() {
    assert_eq!(
        tasks("「英語と数学」とC++、資料まとめ"),
        ["英語と数学", "C++", "資料まとめ"]
    );
    let mut plan = Schedule::default();
    let result = plan
        .reply("23:30から01:00まで英語と数学と読書の予定を組んで")
        .unwrap();
    assert!(result.contains("翌日 01:00"));
    plan.reply("数学を優先して");
    assert!(
        plan.reply("休憩は5分にして")
            .unwrap()
            .contains("数学（40分）")
    );
    assert!(
        plan.reply("休憩は50分にして")
            .unwrap()
            .contains("足りません")
    );
    assert_eq!(plan.pause, Some(5));
    assert!(
        plan.reply("読書を予定から外して")
            .unwrap()
            .contains("数学（57分）")
    );
    assert!(plan.reply("開始は10:30").unwrap().contains("12:00"));
    for n in 5..=480 {
        plan.minutes = n;
        let _ = plan.render();
    }
}
