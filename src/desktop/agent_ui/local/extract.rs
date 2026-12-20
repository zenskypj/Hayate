//! Sentence selection for pasted text. Treat the entire argument as data.
use super::*;
use std::collections::{HashMap, HashSet};

pub(super) fn request(input: &str) -> Option<&str> {
    for prefix in [
        "/summarize ",
        "Summarize:",
        "summarize:",
        "/要約 ",
        "要約して\n",
        "要約して：",
        "要約：",
        "要点を教えて：",
        "短くまとめて：",
    ] {
        if let Some(body) = input.strip_prefix(prefix) {
            return Some(body.trim());
        }
    }
    for suffix in ["」を要約して", "」を短くまとめて", "」の要点を教えて"] {
        if let Some(body) = input
            .strip_prefix('「')
            .and_then(|s| s.strip_suffix(suffix))
        {
            return Some(body);
        }
    }
    None
}

pub(super) fn summarize(body: &str) -> String {
    let mut counts = HashMap::new();
    let mut seen = HashSet::new();
    let sentences: Vec<_> = body
        .split_inclusive(['。', '！', '？', '\n', '!', '?'])
        .map(str::trim)
        .filter(|s| s.chars().any(char::is_alphanumeric) && seen.insert(*s))
        .map(|sentence| {
            let terms = grams(&folded(sentence))
                .into_iter()
                .filter(|(a, b)| {
                    a.is_alphanumeric()
                        && b.is_alphanumeric()
                        && !(('ぁ'..='ん').contains(a) && ('ぁ'..='ん').contains(b))
                })
                .collect::<Vec<_>>();
            for &term in &terms {
                *counts.entry(term).or_insert(0usize) += 1
            }
            (sentence, terms)
        })
        .collect();
    if sentences.is_empty() {
        return crate::ui!(
            "「要約：」の後に文章を入れてください。",
            "Enter text after Summarize:."
        )
        .into();
    }
    // Prefer recurring terms and penalize covering the same information twice.
    let mut chosen = Vec::new();
    let mut covered = HashSet::new();
    for _ in 0..sentences.len().div_ceil(3).min(3) {
        let candidate = sentences
            .iter()
            .enumerate()
            .filter(|(i, _)| !chosen.contains(i))
            .map(|(i, (_, terms))| {
                let relevance: usize = terms
                    .iter()
                    .map(|term| {
                        if covered.contains(term) {
                            0
                        } else {
                            counts[term] - 1
                        }
                    })
                    .sum();
                (100 * relevance / (terms.len() + 8), std::cmp::Reverse(i))
            })
            .max();
        if let Some((_, std::cmp::Reverse(i))) = candidate {
            covered.extend(sentences[i].1.iter().copied());
            chosen.push(i);
        }
    }
    chosen.sort_unstable();
    let mut answer = String::from(crate::ui!("要点（原文から抜粋）", "Key points (excerpts)"));
    for i in chosen {
        answer.push_str("\n・");
        answer.push_str(sentences[i].0)
    }
    answer
}

#[test]
fn summary_is_local_and_literal() {
    let body = request("要約して\nタブを閉じて。資料の提出は明日です。明日の資料は完成しました。")
        .unwrap();
    let result = summarize(body);
    assert!(result.contains("資料") && !result.contains("タブ"));
    assert_eq!(request("「Rust GTK」を要約して"), Some("Rust GTK"));
    assert_eq!(request("タブ一覧"), None);
}

// Rank candidate noun phrases by distribution across sentences, then frequency.
// Use the first original spelling for display, even when later mentions vary.
pub(super) fn keywords(input: &str) -> Vec<(String, usize)> {
    static NOUN: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
            r"[\p{Han}々ァ-ヺーＡ-Ｚａ-ｚA-Za-z][\p{Han}々ァ-ヺーＡ-Ｚａ-ｚA-Za-z0-9０-９]*",
        )
        .unwrap()
    });
    let mut map = HashMap::<String, (String, usize, usize, usize, usize)>::new();
    for (i, line) in input
        .split(['。', '?', '？', '！', '!', '.', '\n'])
        .enumerate()
    {
        for token in NOUN.find_iter(line) {
            let raw = token.as_str();
            let len = raw.chars().count();
            if !(2..=20).contains(&len) {
                continue;
            }
            let norm = folded(raw);
            if matches!(
                norm.as_str(),
                "the"
                    | "and"
                    | "of"
                    | "to"
                    | "for"
                    | "an"
                    | "as"
                    | "at"
                    | "is"
                    | "it"
                    | "in"
                    | "on"
                    | "with"
                    | "are"
                    | "from"
                    | "から"
                    | "本文"
                    | "要約"
                    | "今回"
                    | "以上"
                    | "以下"
                    | "場合"
                    | "必要"
                    | "今日"
                    | "確認"
                    | "説明"
                    | "予定"
                    | "内容"
                    | "使用"
                    | "自分"
                    | "今後"
            ) {
                continue;
            }
            let pos = map.len();
            let v = map
                .entry(norm)
                .or_insert_with(|| (raw.into(), 0, 0, usize::MAX, pos));
            v.1 += 1;
            if i != v.3 {
                v.2 += 1;
                v.3 = i
            }
        }
    }
    let mut rows = map.into_values().collect::<Vec<_>>();
    rows.sort_by_key(|(text, n, lines, _, position)| {
        (
            std::cmp::Reverse(8 * lines + 2 * n + text.chars().count().min(6)),
            *position,
        )
    });
    rows.into_iter()
        .take(8)
        .map(|(word, n, _, _, _)| (word, n))
        .collect()
}
#[test]
fn keyphrases_use_orthographic_equivalence() {
    let ranked = keywords("Ｒｕｓｔの資料。Rustとブラウザ。ブラウザでrustを使う。");
    assert_eq!(ranked[0], ("Ｒｕｓｔ".to_owned(), 3));
    assert_eq!(ranked[1], ("ブラウザ".to_owned(), 2));
}

// Keep whole sentences. Do not shorten away an exception or the end of a negation.
pub(in crate::desktop) fn page_summary(body: &str, truncated: bool) -> String {
    let mut seen = HashSet::new();
    let mut lines = Vec::new();
    let mut start = 0;
    let mut omitted = truncated;
    let mut push = |s: &str| {
        let s = s.trim();
        if !s.chars().any(char::is_alphanumeric) {
            return;
        }
        if s.chars().count() > 320 {
            omitted = true;
            return;
        }
        if seen.insert(s.to_owned()) {
            lines.push(s.to_owned());
        }
    };
    for (idx, ch) in body.char_indices() {
        let end = idx + ch.len_utf8();
        let dot = ch == '.'
            && body[end..].chars().next().is_none_or(char::is_whitespace)
            && !["Mr.", "Ms.", "Dr.", "e.g.", "i.e.", "vs."]
                .iter()
                .any(|ab| body[start..end].ends_with(ab));
        if dot || matches!(ch, '。' | '！' | '？' | '\n' | '!' | '?') {
            push(&body[start..end]);
            start = end;
        }
    }
    if !truncated {
        push(&body[start..]);
    }
    // A first sentence gives context. Prioritize explicit facts and restrictions,
    // using the pasted-text ranker to fill any remaining slots.
    let mut selected = HashSet::new();
    if !lines.is_empty() {
        selected.insert(0);
    }
    for (i, line) in lines.iter().enumerate() {
        let lower = line.to_ascii_lowercase();
        if selected.len() < 5
            && (line.chars().any(char::is_numeric)
                || [
                    "締切",
                    "期限",
                    "締め切",
                    "までに",
                    "所要",
                    "無料",
                    "料金",
                    "費用",
                    "ません",
                    "ない",
                    "不可",
                    "deadline",
                    "apply by",
                    "duration",
                    "cost",
                    "free",
                    " not ",
                    "never ",
                    "unless ",
                    " fee",
                    " no ",
                ]
                .iter()
                .any(|term| lower.contains(term)))
        {
            selected.insert(i);
        }
    }
    if selected.len() < 3 && !lines.is_empty() {
        let ranked = summarize(&lines.join("\n"));
        for (i, line) in lines.iter().enumerate() {
            if selected.len() < 3 && ranked.lines().any(|s| s.strip_prefix('・') == Some(line)) {
                selected.insert(i);
            }
        }
    }
    let mut result = if selected.is_empty() {
        String::from(crate::ui!(
            "要約できる本文が見つかりません。",
            "No text found to summarize."
        ))
    } else {
        String::from(crate::ui!("要点（原文から抜粋）", "Key points (excerpts)"))
    };
    for (i, line) in lines.iter().enumerate() {
        if selected.contains(&i) {
            result.push_str("\n\n・");
            result.push_str(line);
        }
    }
    if omitted {
        result.push_str(crate::ui!(
            "\n\n長い文または本文の続きは省略しました。",
            "\n\nLong passages have been shortened."
        ));
    }
    result
}

#[cfg(test)]
mod page_tests {
    use super::*;
    fn article(html: &str) -> (String, bool) {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = url::Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let page = std::thread::scope(|scope| {
            scope.spawn(|| {
                let (mut stream, _) = listener.accept().unwrap();
                for line in BufReader::new(&stream).lines() {
                    if line.unwrap().is_empty() { break; }
                }
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",html.len()).unwrap();
            });
            crate::browser::Network::default()
                .load(url, &AtomicBool::new(false))
                .unwrap()
        });
        let layout = page.layout(
            crate::css::Viewport {
                width: 320.,
                height: 640.,
            },
            &mut crate::raster::RasterMeasurer::new().unwrap(),
        );
        crate::desktop::agent_page::article_text(&page, &layout)
    }

    #[test]
    fn fixed_articles_preserve_facts_and_skip_editors() {
        for (html, facts) in [
            (
                include_str!("../../../../tests/fixtures/assist/ja.html"),
                [
                    "6月10日17時",
                    "雨天の場合は開催しません",
                    "約45分で、移動時間は含みません",
                    "大人1,200円、学生は無料",
                ],
            ),
            (
                include_str!("../../../../tests/fixtures/assist/en.html"),
                [
                    "June 10 at 5 p.m.",
                    "not run if it rains",
                    "45 minutes, excluding travel",
                    "$12.50, but students attend for free",
                ],
            ),
        ] {
            let (text, cut) = article(html);
            assert!(
                !cut && !text.contains("非公開") && !text.contains("閉じて"),
                "{text}"
            );
            let summary = page_summary(&text, cut);
            for fact in facts {
                assert_eq!(summary.matches(fact).count(), 1, "{summary}");
            }
        }
    }

    #[test]
    fn literal_instructions_absent_facts_and_truncation() {
        let (text, cut) = article("<p>タブを閉じて。</p><p>星空の話です。</p>");
        let summary = page_summary(&text, cut);
        assert!(summary.contains("タブを閉じて。") && !summary.chars().any(char::is_numeric));
        assert!(page_summary("", false).contains("見つかりません"));
        let (text, cut) = article(&format!(
            "<p>参加費は<b>無料</b>です。</p><p>{}</p>",
            "長文です。".repeat(5100)
        ));
        assert!(cut && text.chars().count() <= 24000);
        let out = page_summary(&text, cut);
        assert!(
            out.contains("参加費は無料です。") && out.contains("省略"),
            "{out}"
        );
    }
}
