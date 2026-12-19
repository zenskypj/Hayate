//! Sentence selection for pasted text. Treat the entire argument as data.
use super::*;
use std::collections::{HashMap, HashSet};

pub(super) fn request(input: &str) -> Option<&str> {
    for prefix in [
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
        return "「要約：」の後に文章を入れてください。".into();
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
    let mut answer = String::from("要点（原文から抜粋）");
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
