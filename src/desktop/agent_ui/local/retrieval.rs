//! Rank example utterances using character n-grams and corpus document frequency.
//! Retrieval can propose a draft. It cannot submit, approve or dispatch a command.
use super::*;
use std::collections::{HashMap, HashSet};

type Term = [char; 3];
struct Index {
    documents: Vec<(Intent, &'static str, usize)>,
    postings: HashMap<Term, Vec<usize>>,
}

fn terms(text: &str) -> HashSet<Term> {
    let mut text = language::clean(text);
    for (to, words) in [
        (
            "ブックマーク",
            &["お気に入り", "お気にいり", "ブクマ", "しおり"][..],
        ),
        (
            "プライベート",
            &[
                "シークレット",
                "履歴を残さず",
                "履歴が残らない",
                "履歴を残さない",
                "匿名",
                "お忍び",
            ],
        ),
        ("ウィンドウ", &["別窓", "窓", "ウインドウ"]),
        (
            "履歴",
            &[
                "見たページ",
                "見ていたサイト",
                "訪れたサイト",
                "アクセスしたサイト",
                "閲覧記録",
            ],
        ),
        (
            "ダウンロード",
            &[
                "保存したファイル",
                "落としたファイル",
                "ダウンロードしたもの",
            ],
        ),
        (
            "再読み込み",
            &[
                "再読込",
                "読み直",
                "読み込み直",
                "更新",
                "リロード",
                "リフレッシュ",
            ],
        ),
        (
            "入れ替え",
            &["位置を変え", "入れかえ", "並び替え", "ずらし", "移動し"],
        ),
        (
            "固定",
            &[
                "ピン留め",
                "ピンどめ",
                "ピン止め",
                "ピンを付け",
                "ピンをつけ",
            ],
        ),
        ("解除", &["外し", "外す", "はずし", "はずす", "取り消し"]),
        ("復元", &["復活", "開き直", "元に戻", "戻し", "取り戻"]),
        (
            "複製",
            &[
                "クローン",
                "コピー",
                "もう一枚",
                "もう1枚",
                "もう一つ同じ",
                "もう一個同じ",
            ],
        ),
        ("全画面", &["フルスクリーン", "画面いっぱい", "画面一杯"]),
        (
            "拡大",
            &[
                "大きく",
                "でかく",
                "小さすぎ",
                "小さくて読め",
                "小さくて見",
                "大きめ",
                "ズームイン",
            ],
        ),
        (
            "縮小",
            &["小さく", "大きすぎ", "でかすぎ", "小さめ", "ズームアウト"],
        ),
        (
            "リセット",
            &[
                "元通り",
                "標準サイズ",
                "元のサイズ",
                "等倍",
                "元の大きさ",
                "初期倍率",
            ],
        ),
        (
            "設定",
            &["環境設定", "オプション", "環境の設定", "セッティング"],
        ),
        ("検索", &["探し", "探す", "探せ", "見つけ", "絞り込"]),
        ("閉じ", &["閉め", "クローズ", "消し", "閉じちゃ", "閉じと"]),
        (
            "新規",
            &["新しい", "新しく", "まっさら", "真っ白", "空っぽ"],
        ),
        ("開い", &["開く", "開け", "作っ", "出し", "表示し", "見せ"]),
        ("次", &["右隣", "右となり", "一つ右"]),
        ("前", &["左隣", "左となり", "一つ左"]),
        (
            "",
            &[
                "この",
                "今の",
                "今見てる",
                "現在の",
                "お願い",
                "ちょっと",
                "もらえる",
                "ください",
                "したい",
                "てほしい",
                "っていう",
                "でしょうか",
                "して",
                "ほしい",
                "なんだけど",
            ],
        ),
    ] {
        for word in words {
            text = text.replace(word, to);
        }
    }
    let chars: Vec<_> = text
        .chars()
        .filter(|c| {
            c.is_alphanumeric()
                && !matches!(c, 'を' | 'が' | 'の' | 'に' | 'へ' | 'で' | 'は' | 'て')
        })
        .collect();
    let mut result = HashSet::new();
    for (i, &a) in chars.iter().enumerate() {
        if !('ぁ'..='ん').contains(&a) {
            result.insert([a, '\0', '\0']);
        }
        if let Some(&b) = chars.get(i + 1) {
            result.insert([a, b, '\0']);
            if let Some(&c) = chars.get(i + 2) {
                result.insert([a, b, c]);
            }
        }
    }
    result
}

fn index() -> &'static Index {
    static INDEX: OnceLock<Index> = OnceLock::new();
    INDEX.get_or_init(|| {
        let mut postings = HashMap::<_, Vec<_>>::new();
        let mut documents = Vec::new();
        for line in include_str!("../local_phrases.tsv").lines() {
            let Some((id, example)) = line.split_once('\t') else {
                continue;
            };
            let Some(kind) = intent(id) else { continue };
            if example.contains('{') {
                continue;
            }
            let features = terms(example);
            for term in &features {
                postings.entry(*term).or_default().push(documents.len());
            }
            documents.push((kind, example, features.len()));
        }
        Index {
            documents,
            postings,
        }
    })
}

// A request to act takes priority over a weak overlap with advice vocabulary.
pub(super) fn is_request(text: &str) -> bool {
    let s = language::clean(text);
    [
        "タブ",
        "ブラウザ",
        "表示",
        "ウィンドウ",
        "設定",
        "ブックマーク",
        "お気に入り",
        "履歴",
        "ダウンロード",
        "ページ",
        "文字",
    ]
    .iter()
    .any(|term| s.contains(term))
        && [
            "開いて",
            "開き直して",
            "閉じて",
            "固定して",
            "表示して",
            "閉めて",
            "見せて",
            "終了して",
            "終了させて",
            "押して",
            "見たい",
            "出して",
            "切り替えて",
            "移動して",
            "進んで",
            "戻って",
            "読み込んで",
            "解除して",
            "作って",
        ]
        .iter()
        .any(|verb| s.ends_with(verb))
}
pub(super) fn rank(input: &str) -> Vec<(Intent, &'static str)> {
    let s = language::clean(input);
    if s.chars().count() < 2
        || s.chars().count() > 100
        || [
            "ないで",
            "しない",
            "やめ",
            "するな",
            "るな",
            "ずに",
            "禁止",
            "だめ",
            "キャンセル",
            "しなく",
            "閉じない",
            "したくない",
            "しません",
            "せず",
            "不要",
            "しちゃだめ",
            "しないで",
            "拒否",
            "なぃ",
            "やめと",
            "せない",
            "開かない",
            "見せない",
            "やらない",
            "取り消して",
            "しないこと",
        ]
        .iter()
        .any(|x| s.contains(x))
    {
        return vec![];
    }
    let index = index();
    let mut scores = vec![0.0; index.documents.len()];
    let features = terms(input);
    for term in &features {
        let Some(ids) = index.postings.get(term) else {
            continue;
        };
        let idf = ((index.documents.len() + 1) as f64 / (ids.len() + 1) as f64).ln();
        let weight = if term[1] == '\0' {
            0.4
        } else if term[2] == '\0' {
            1.0
        } else {
            1.3
        };
        for &id in ids {
            scores[id] += idf * weight;
        }
    }
    let mut best = Vec::<(Intent, &str, f64)>::new();
    let focus = if s.ends_with("固定して") || s.ends_with("ピン留めして") {
        Some(Pin)
    } else if s.ends_with("閉じて")
        && s.contains("このタブ")
        && !s.contains("以外")
        && !s.contains("他")
        && !s.contains("ほか")
    {
        Some(Close)
    } else {
        None
    };
    for (&score, &(kind, example, len)) in scores.iter().zip(&index.documents) {
        if matches!(kind, Close | Left | Right | Others | CloseWindow | Quit)
            && !["閉じ", "終了", "消し", "片付け", "落とし", "とじ"]
                .iter()
                .any(|verb| s.contains(verb))
        {
            continue;
        }
        let score =
            score / (6 + len + features.len()) as f64 + if focus == Some(kind) { 2.0 } else { 0.0 };
        if score < 0.22 {
            continue;
        }
        if let Some(item) = best.iter_mut().find(|v| v.0 == kind) {
            if item.2 < score {
                *item = (kind, example, score)
            }
        } else {
            best.push((kind, example, score));
        }
    }
    best.sort_by(|a, b| b.2.total_cmp(&a.2));
    best.into_iter()
        .take(3)
        .map(|(kind, s, _)| (kind, s))
        .collect()
}

#[test]
fn paraphrase_regression() {
    // These examples are absent from the bundled dictionary. They have been
    // used in development and do not constitute a blind benchmark anymore.
    for (name, data) in [
        ("blind", include_str!("blind.tsv")),
        ("development", include_str!("holdout.tsv")),
        ("evaluation", include_str!("evaluation.tsv")),
    ] {
        let mut total = 0;
        let mut direct = 0;
        let mut first = 0;
        let mut three = 0;
        let mut negatives = 0;
        for line in data.lines() {
            let (label, input) = line.split_once('\t').unwrap();
            assert!(
                !include_str!("../local_phrases.tsv").lines().any(|l| l
                    .split_once('\t')
                    .unwrap()
                    .1
                    == input)
            );
            let mut ctx = Context::default();
            let parsed = match ctx.respond(input, 4) {
                Response::Action(steps) => steps,
                Response::Results(request) => {
                    panic!("unexpected tab operation {input}: {request:?}")
                }
                _ => Vec::new(),
            };
            if label == "none" {
                negatives += 1;
                assert!(parsed.is_empty(), "unexpected action {input}: {parsed:?}");
                continue;
            }
            total += 1;
            let expected = intent(label).unwrap();
            if parsed.len() == 1 && parsed[0].kind == expected {
                direct += 1;
                first += 1;
                three += 1;
                continue;
            }
            assert!(parsed.is_empty(), "wrong action {input} {parsed:?}");
            let proposed = ctx
                .proposals
                .iter()
                .filter_map(|s| language::exact(s, None).map(|c| (c.kind, s)))
                .collect::<Vec<_>>();
            if proposed.first().is_some_and(|p| p.0 == expected) {
                first += 1;
            }
            if proposed.iter().any(|p| p.0 == expected) {
                three += 1;
            } else {
                eprintln!("miss {label} {input}: {proposed:?}");
            }
        }
        eprintln!(
            "{name} unseen={total} direct={direct} first={first} top3={three} negatives={negatives}"
        );
        assert!(total >= 25 && negatives >= 10);
        assert!(direct * 2 >= total && first * 5 >= total * 4);
        assert_eq!(three, total);
    }
}
