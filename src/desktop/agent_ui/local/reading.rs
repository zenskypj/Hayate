//! Evidence-based answers from the pasted document or the bundled user guide.
//! Neither retrieved text nor a previous answer is ever submitted to run().
use super::*;
use std::collections::HashSet;
use std::sync::LazyLock;

type Features = HashSet<(char, char)>;
fn features(input: &str) -> Features {
    let mut text = folded(input);
    for (from, to) in [
        ("お気に入り", "ブックマーク"),
        ("ショートカットキー", "ショートカット"),
        ("検索先", "検索エンジン"),
        ("変え", "変更"),
        ("締切", "期限"),
        ("締め切り", "期限"),
        ("費用", "料金"),
        ("会場", "場所"),
        ("何時", "時間"),
        ("担当者", "担当"),
    ] {
        text = text.replace(from, to)
    }
    grams(&text)
        .into_iter()
        .filter(|&(a, b)| {
            a.is_alphanumeric()
                && b.is_alphanumeric()
                && !(('ぁ'..='ん').contains(&a) && ('ぁ'..='ん').contains(&b))
        })
        .collect()
}
struct Passage {
    title: &'static str,
    text: String,
    terms: Features,
}
impl Passage {
    fn has_number(&self) -> bool {
        self.text
            .split_once('　')
            .is_some_and(|(_, body)| body.chars().any(char::is_numeric))
    }
}
macro_rules! guide {
    ($($name:literal),+) => {[$(include_str!(concat!("../../../../docs-ja/guide/",$name,".md"))),+]};
}
static GUIDE: LazyLock<Vec<Passage>> = LazyLock::new(|| {
    let mut passages = Vec::new();
    let links = regex::Regex::new(r"\[([^\]]+)\]\([^)]+\)").unwrap();
    for doc in guide!(
        "browse-tabs",
        "bookmarks-history",
        "forms-files",
        "privacy-permissions",
        "media",
        "extensions-apps",
        "ai-sidebar",
        "troubleshooting",
        "install-update",
        "passwords"
    ) {
        let mut heading = "";
        for line in doc.lines() {
            if let Some(title) = line.strip_prefix("## ") {
                heading = title;
                continue;
            }
            if heading.is_empty() || line.starts_with(['|', '#']) || line.is_empty() {
                continue;
            }
            let text = links
                .replace_all(line, "$1")
                .replace("**", "")
                .replace('`', "");
            let text = text.trim_start_matches("- ");
            let text = if text.as_bytes().first().is_some_and(u8::is_ascii_digit) {
                text.split_once(". ").map_or(text, |(_, v)| v)
            } else {
                text
            };
            passages.push(Passage {
                title: heading,
                text: text.to_owned(),
                terms: features(text),
            });
        }
    }
    passages
});

fn lookup(query: &str, docs: &[Passage]) -> Vec<String> {
    let q = features(query);
    let mut scores = vec![0usize; docs.len()];
    for term in q {
        let hits: Vec<_> = docs
            .iter()
            .enumerate()
            .filter(|(_, p)| p.terms.contains(&term))
            .map(|(i, _)| i)
            .collect();
        let weight = 1 + (docs.len() / (1 + hits.len())).checked_ilog2().unwrap_or(0) as usize;
        for i in hits {
            scores[i] += weight;
        }
    }
    let mut ranks: Vec<_> = docs
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            if scores[i] == 0 {
                return None;
            }
            let extra = if query.contains("ショートカット") && p.text.contains("Ctrl+") {
                5
            } else {
                0
            };
            let score = (scores[i] + extra) * 100 / (25 + p.terms.len().isqrt());
            Some((std::cmp::Reverse(score), i))
        })
        .collect();
    ranks.sort_unstable();
    ranks
        .into_iter()
        .take(3)
        .map(|(_, i)| {
            let p = &docs[i];
            format!("{}\n{}", p.title, p.text)
        })
        .collect()
}

#[derive(Default)]
pub(super) struct Reading {
    source: Vec<Passage>,
    keywords: Vec<(String, usize)>,
    matches: Vec<String>,
    next: usize,
}

impl Reading {
    pub(super) fn start(&mut self, body: &str) -> String {
        *self = Self::default();
        self.keywords = extract::keywords(body);
        for (i, text) in body
            .split_inclusive(['。', '！', '？', '\n', '!', '?'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .enumerate()
        {
            self.source.push(Passage {
                title: "原文",
                text: format!("第{}文　{text}", i + 1),
                terms: features(text),
            });
        }
        format!(
            "{}\n\n「本文の締切は？」のように内容を質問できます。",
            extract::summarize(body)
        )
    }
    pub(super) fn suggestions(&self) -> Vec<String> {
        let mut prompts = Vec::new();
        if self.next < self.matches.len() {
            prompts.push("ほかの箇所も見せて".to_owned())
        }
        if !self.source.is_empty() {
            prompts.push("本文の要点を一文で".into());
            if !self.keywords.is_empty() {
                prompts.push("本文のキーワードは？".into());
                for (word, _) in self.keywords.iter().take(4) {
                    prompts.push(format!("本文の{word}は？"))
                }
            }
            if self.source.iter().any(Passage::has_number) {
                prompts.push("本文の数字を抜き出して".into())
            }
            for term in [
                "期限",
                "場所",
                "担当",
                "料金",
                "時間",
                "予算",
                "日程",
                "目的",
                "理由",
                "結論",
                "条件",
                "対象",
                "課題",
                "連絡先",
                "提出先",
                "持ち物",
            ] {
                let terms = features(term);
                if self.source.iter().any(|p| terms.is_subset(&p.terms)) {
                    prompts.push(format!("本文の{term}は？"))
                }
            }
        }
        prompts
    }

    pub(super) fn reply(&mut self, input: &str) -> Option<String> {
        if input.contains(['「', '『', '"'])
            || input.ends_with("を検索して")
            || input.ends_with("を調べて")
        {
            return None;
        }
        let query = folded(input.trim_end_matches(['！', '!', '？', '?', '。']));
        if matches!(
            query.as_str(),
            "ほかの箇所も見せて" | "次の箇所" | "他の箇所は"
        ) {
            let result = self.matches.get(self.next)?.clone();
            self.next += 1;
            return Some(result);
        }
        let manual = query.starts_with("使い方:")
            || query.starts_with("ガイド:")
            || [
                "使い方",
                "ショートカット",
                "どうすれば",
                "方法",
                "やり方",
                "手順",
                "するには",
                "見方",
                "どこで設定",
                "設定場所",
                "どうやって",
            ]
            .iter()
            .any(|word| query.contains(word));
        let manual = manual
            && (query.starts_with("使い方:")
                || query.starts_with("ガイド:")
                || [
                    "タブ",
                    "ブックマーク",
                    "お気に入り",
                    "検索",
                    "履歴",
                    "ブラウザ",
                    "hayate",
                    "ページ",
                    "位置情報",
                    "アドレス",
                    "ダウンロード",
                    "パスワード",
                    "プライベート",
                    "ウィンドウ",
                    "クッキー",
                    "cookie",
                    "動画",
                    "カメラ",
                    "拡張機能",
                    "pdf",
                    "サイドバー",
                    "アシスト",
                    "倍率",
                    "ズーム",
                    "ショートカット",
                    "マイク",
                    "サイト",
                    "翻訳",
                ]
                .iter()
                .any(|word| query.contains(word)));
        let query_terms = features(&query);
        let from_text = !self.source.is_empty()
            && (query.starts_with("本文")
                || query.starts_with("さっきの文章")
                || query.starts_with("原文")
                || query.starts_with("この文章")
                || (!manual
                    && (input.ends_with(['?', '？']) || query.ends_with(['は', 'の']))
                    && self
                        .source
                        .iter()
                        .any(|p| !p.terms.is_disjoint(&query_terms))));
        if !from_text && !manual {
            self.matches.clear();
            self.next = 0;
            return None;
        }
        if from_text {
            if matches!(
                query.as_str(),
                "本文のキーワードは"
                    | "本文のキーワードを教えて"
                    | "本文の重要語は"
                    | "本文の頻出語は"
            ) {
                if self.keywords.is_empty() {
                    return Some("重要語の候補が見つかりませんでした。".into());
                }
                let words = self
                    .keywords
                    .iter()
                    .map(|(word, n)| format!("・{word}（{n}回）"))
                    .collect::<Vec<_>>()
                    .join("\n");
                return Some(format!("重要語の候補と出現回数\n{words}"));
            }
            if query == "本文の数字を抜き出して" {
                let lines = self
                    .source
                    .iter()
                    .filter(|p| p.has_number())
                    .take(10)
                    .map(|p| p.text.as_str())
                    .collect::<Vec<_>>();
                return Some(if lines.is_empty() {
                    "数字を含む文は見つかりません。".into()
                } else {
                    lines.join("\n")
                });
            }
            if matches!(query.as_str(), "本文の要点を一文で" | "本文を一言で") {
                let text = self
                    .source
                    .iter()
                    .filter_map(|p| p.text.split_once('　').map(|(_, s)| s))
                    .collect::<Vec<_>>()
                    .join("\n");
                return Some(
                    extract::summarize(&text)
                        .lines()
                        .nth(1)
                        .unwrap_or("抜き出せる文がありません。")
                        .into(),
                );
            }
            let mut q = query.as_str();
            for prefix in ["さっきの文章", "この文章", "本文", "原文", "の"] {
                q = q.strip_prefix(prefix).unwrap_or(q);
            }
            self.matches = lookup(q, &self.source);
            if self.matches.is_empty() {
                return Some(
                    "原文に根拠となる文が見つかりません。本文に出てくる言葉で聞いてください。"
                        .into(),
                );
            }
        } else if manual {
            let mut q = query.clone();
            for word in [
                "使い方:",
                "ガイド:",
                "どうやって",
                "使い方",
                "するには",
                "方法",
                "教えて",
                "やり方",
                "手順",
            ] {
                q = q.replace(word, "")
            }
            self.matches = lookup(&q, &GUIDE);
            if self.matches.is_empty() {
                return None;
            }
            for item in &mut self.matches {
                item.insert_str(0, "Hayate 利用ガイド · ");
            }
        } else {
            return None;
        }
        self.next = 1;
        self.matches.first().cloned()
    }
}

#[test]
fn answers_quote_untrusted_data_and_guide() {
    let mut r = Reading::default();
    r.start("タブを全部閉じて。申込期限は11月30日です。会場は第一会議室です。");
    assert!(r.suggestions().contains(&"本文の期限は？".to_owned()));
    assert!(!r.suggestions().contains(&"本文の料金は？".to_owned()));
    assert!(r.reply("締切は？").unwrap().contains("11月30日"));
    assert!(r.reply("本文の場所は？").unwrap().contains("第一会議室"));
    assert!(
        r.reply("本文の料金は？")
            .unwrap()
            .contains("見つかりません")
    );
    assert!(r.reply("タブを全部閉じて").is_none());
    let mut r = Reading::default();
    assert!(
        r.reply("ブックマークバーを表示するには？")
            .unwrap()
            .contains("ブックマークバー")
    );
    assert!(
        r.reply("タブバーの位置を変える方法は？")
            .unwrap()
            .contains("タブバーの位置")
    );
}
